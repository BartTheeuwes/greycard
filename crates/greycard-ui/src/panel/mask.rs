//! The Masks tab: the shapes, their handles and outlines on the view, and
//! the masks baked for the viewport.
//!
//! The curvature model of the linear gradient (edge distance
//! `d = y0 - c * x0^2`) is the idea used by darktable's gradient mask;
//! the formula alone, no code of it.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use crate::tr;
use greycard_edit::brush::{Op, Raster, Stroke};
use greycard_edit::mask::{
    Component, LinearRamp, MIN_RADIUS, Mask, Mode, Pick, Pos, Shape, on_angle_step,
};
use greycard_edit::retouch::{Method as RetouchMethod, Patch};
use greycard_edit::{Adjustment, Edit, Look};
use greycard_render::refine::{Edged, MaskPicture};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ai::{Key, prompted};
use crate::finish::{Local, MAX_LOCALS, RasterRef};
use crate::panel::assets::offer_model;
use crate::panel::cull::leave_cull;
use crate::panel::edit::{develop_soon, read_edit, show_edit, show_names};
use crate::panel::retouch::show_patches;
use crate::panel::viewport::{
    ViewMap, source_aspect, source_known, source_to_view, view_on_picture, view_to_source,
};
use crate::worker::{Job, Worker};
use crate::{App, Pt, Shared, State, WORKER};

// What to do for a learned shape wanted, decided in the engine so an
// export with no window picks the same file.
pub(crate) use greycard_engine::ai::{Step, edge_offer, step};

/// The ellipse a round shape's two radii make as the view shows them:
/// its turn in degrees, then its half axes, the first the one nearer
/// the first radius. Square to each other on the view, as a turn
/// leaves them, the radii are the axes. A stretch, a shear, or a
/// keystone leans one into the other, and the axes are those of the
/// ellipse the two are conjugate radii of, which runs through both
/// handles.
fn ellipse_of(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32) {
    let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
    if (a.0 * b.0 + a.1 * b.1).abs() <= 1e-4 * la * lb {
        return (a.1.atan2(a.0).to_degrees(), la, lb);
    }
    // The radii as a matrix's columns, times its transpose: the axes
    // are that product's own directions, their lengths its values'
    // roots.
    let (xx, xy, yy) = (
        a.0 * a.0 + b.0 * b.0,
        a.0 * a.1 + b.0 * b.1,
        a.1 * a.1 + b.1 * b.1,
    );
    let turn = 0.5 * (2.0 * xy).atan2(xx - yy);
    let (mid, spread) = ((xx + yy) / 2.0, ((xx - yy) / 2.0).hypot(xy));
    let (long, short) = ((mid + spread).sqrt(), (mid - spread).max(0.0).sqrt());
    let (s, c) = turn.sin_cos();
    let (along, across) = (a.0 * c + a.1 * s, a.1 * c - a.0 * s);
    if along.abs() >= across.abs() {
        let turn = if along < 0.0 {
            turn + std::f32::consts::PI
        } else {
            turn
        };
        (turn.to_degrees(), long, short)
    } else {
        let quarter = std::f32::consts::FRAC_PI_2.copysign(across);
        ((turn + quarter).to_degrees(), short, long)
    }
}

/// How many stretches a curved guide line is drawn in, each a quadratic
/// Bezier: exact but under a keystone, which bends one a little
/// otherwise, so they are short.
const CURVE_PIECES: usize = 64;

/// A curved linear gradient's lines on the view, one a handle in the
/// handles' order, as a Path's commands: the parabolas its mask is
/// level along (`d = y0 - c * x0^2`, the idea used by darktable's
/// gradient mask), where they cross the picture. None for a straight
/// one, whose lines are drawn by their angles.
fn curves_of(
    map: &ViewMap,
    (from, to, curvature): (Pos, Pos, f32),
    aspect: f32,
) -> Vec<slint::SharedString> {
    use std::fmt::Write;
    let Some(ramp) = LinearRamp::new(from, to, curvature, aspect).filter(|r| r.bend != 0.0) else {
        return Vec::new();
    };
    // Along the edge, as far as the picture's corners reach.
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let along = [(0.0, 0.0), (1.0, 0.0), (0.0, aspect), (1.0, aspect)]
        .map(|(u, v)| ((u - from[0]) * dy - (v - from[1]) * dx) / dx.hypot(dy));
    let low = along.iter().copied().fold(f32::INFINITY, f32::min);
    let high = along.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let at = |i: usize| low + (high - low) * i as f32 / CURVE_PIECES as f32;
    let on_picture = |(u, v): (f32, f32)| (0.0..=1.0).contains(&u) && (0.0..=aspect).contains(&v);
    [0.5, 0.0, 1.0]
        .map(|t| {
            let mut path = String::new();
            let mut drawing = false;
            for (a, b) in (0..CURVE_PIECES).map(|i| (at(i), at(i + 1))) {
                let (p, q) = (ramp.point(t, a), ramp.point(t, b));
                let c = ramp.control(t, a, b);
                let [vp, vc, vq] = [p, c, q].map(|p| map.to_view(p.0, p.1));
                let finite = [vp, vc, vq]
                    .iter()
                    .all(|p| p.0.is_finite() && p.1.is_finite());
                if !finite || !(on_picture(p) || on_picture(q)) {
                    drawing = false;
                    continue;
                }
                if !drawing {
                    let _ = write!(path, "M{:.1} {:.1} ", vp.0, vp.1);
                }
                let _ = write!(path, "Q{:.1} {:.1} {:.1} {:.1} ", vc.0, vc.1, vq.0, vq.1);
                drawing = true;
            }
            path.into()
        })
        .into()
}

/// The least distance, in view pixels, between a feather dot and the
/// center or the axis end it sits between: enough to clear their boxes.
const DOT_GAP: f32 = 20.0;

/// Keeps a radial's feather dots, in view pixels, off its center and its
/// axis ends, where they could not be grabbed. Each stays on its own
/// axis, halfway along when the axis is too short for both gaps. Only
/// the drawing moves: a drag starts from the shape's own handle, so the
/// feather does not jump at the press.
fn space_feather_dots(handles: &mut [Pt]) {
    use greycard_edit::mask::handles::{RADIAL_CENTER, RADIAL_COUNT, RADIAL_ENDS, RADIAL_FEATHERS};
    if handles.len() != RADIAL_COUNT {
        return;
    }
    let center = handles[RADIAL_CENTER].clone();
    for (end, dot) in RADIAL_ENDS.zip(RADIAL_FEATHERS) {
        let (ax, ay) = (handles[end].x - center.x, handles[end].y - center.y);
        let length = ax.hypot(ay);
        if length <= f32::EPSILON {
            continue;
        }
        let at = (handles[dot].x - center.x).hypot(handles[dot].y - center.y);
        let gap = DOT_GAP.min(length / 2.0);
        let t = at.clamp(gap, length - gap) / length;
        handles[dot] = Pt {
            x: center.x + ax * t,
            y: center.y + ay * t,
        };
    }
}

/// The chosen shape's handles and outline on the view, at every frame.
///
/// None until the open frame's size is known ([`source_known`]).
pub(crate) fn show_shape(st: &State, app: &App, edit: &Edit) {
    pins::show_pins(st, app, edit);
    let known = source_known(st);
    let Some(component) = chosen_shape(st, app, edit).filter(|_| known) else {
        app.set_mask_kind("".into());
        return;
    };
    let map = ViewMap::of(st, app);
    let mut handles: Vec<Pt> = component
        .shape
        .handles()
        .into_iter()
        .map(|(u, v)| {
            let (x, y) = map.to_view(u, v);
            Pt { x, y }
        })
        .collect();
    let (mut angle, mut rx, mut ry) = (0.0f32, 0.0f32, 0.0f32);
    let mut lines = Vec::new();
    let mut curves = Vec::new();
    match component.shape {
        Shape::Linear {
            from,
            to,
            curvature,
        } => {
            // The shape is level along lines square to it in the
            // source; each handle's line is the view's picture of the
            // one through it, which a keystone tilts off square on the
            // view and apart from the others. Taken from the map's
            // derivative at the handle: a second point mapped instead
            // goes wrong past the horizon. A gradient of no length
            // draws them upright, as one always has. The fourth
            // handle, the turn knob past `to`, has no line.
            let n = (from[1] - to[1], to[0] - from[0]);
            lines = component
                .shape
                .handles()
                .into_iter()
                .take(greycard_edit::mask::handles::LINEAR_TURN)
                .map(|at| {
                    if n == (0.0, 0.0) {
                        return 90.0;
                    }
                    let (x, y) = map.direction_on_view(at, n);
                    y.atan2(x).to_degrees()
                })
                .collect();
            angle = lines[0];
            curves = curves_of(&map, (from, to, curvature), source_aspect(st));
        }
        Shape::Radial { .. } => {
            let (cx, cy) = (handles[0].x, handles[0].y);
            let (ax, ay) = (handles[1].x - cx, handles[1].y - cy);
            let (bx, by) = (handles[3].x - cx, handles[3].y - cy);
            (angle, rx, ry) = ellipse_of((ax, ay), (bx, by));
        }
        Shape::Brush { .. }
        | Shape::Subject {}
        | Shape::Background {}
        | Shape::Sky { .. }
        | Shape::Landscape { .. }
        | Shape::Object { .. }
        | Shape::Part { .. }
        | Shape::Luminance { .. }
        | Shape::Color { .. }
        | Shape::Depth { .. }
        | Shape::Unknown => {}
    }
    // A point off the plane reaching a path panics in the renderer:
    // whatever else brings one, the outline sits this frame out. Said
    // at debug, since it is said at every frame drawn.
    let finite = handles.iter().all(|p| p.x.is_finite() && p.y.is_finite())
        && [angle, rx, ry].iter().chain(&lines).all(|v| v.is_finite());
    if !finite {
        tracing::debug!(
            "mask: the chosen {} shape maps off the view; its outline is left out",
            component.shape.name()
        );
        app.set_mask_kind("".into());
        return;
    }
    match component.shape {
        Shape::Linear { .. } => {
            app.set_mask_angle(angle);
            crate::panel::startup::sync_rows(&st.develop.mask_line_angles, lines);
            crate::panel::startup::sync_rows(&st.develop.mask_line_curves, curves);
        }
        Shape::Radial { feather, .. } => {
            app.set_mask_angle(angle);
            app.set_mask_rx(rx);
            app.set_mask_ry(ry);
            app.set_mask_feather_scale(1.0 - feather.clamp(0.0, 1.0));
            space_feather_dots(&mut handles);
        }
        _ => {}
    }
    crate::panel::startup::sync_rows(&st.develop.mask_handles, handles);
    app.set_mask_kind(component.shape.name().into());
}

/// The shape the panel has chosen, while no crop or placing hides it.
pub(crate) fn chosen_shape(st: &State, app: &App, edit: &Edit) -> Option<Component> {
    st.develop
        .target
        .filter(|_| !app.get_crop_mode() && st.develop.placing.is_none())
        .and_then(|i| edit.adjustments.get(i))
        .and_then(|a| a.mask.components.get(app.get_component().max(0) as usize))
        .cloned()
}

/// Zoom to use for a view of `vw` by `vh`: the state's, or fit.
/// A shape being drawn: what kind, where the press was in the
/// masks' units, and which adjustment it makes.
pub(crate) struct Placing {
    pub(crate) kind: Shape,
    pub(crate) mode: Mode,
    pub(crate) from: (f32, f32),
    /// The adjustment it goes to, and the component it is there once
    /// a press has made it. A brush keeps its component between
    /// strokes.
    pub(crate) index: usize,
    pub(crate) component: Option<usize>,
    /// An object's press has become a box.
    pub(crate) boxed: bool,
    /// The press under way is the right button's: a pick that takes
    /// away, which no travel of the pointer makes a box.
    pub(crate) right: bool,
    /// Shift at the press, then as each move of the drag reads it: a
    /// linear held to steps of its angle, a radial to a circle.
    pub(crate) held: bool,
    /// The strokes this brush drew since it was taken, as each was
    /// let go: Shift's click draws straight on from the shape's last
    /// stroke only when it is one of them (`panel::straight`), never
    /// from one an undo or a redo put there.
    pub(crate) drawn: Vec<Stroke>,
}

/// Shift's hold on a linear gradient: `p`, the end that moves, put so
/// the gradient's middle line, where it is half, lies on the view at
/// the nearest angle step, with a Straighten or a keystone between the
/// two. `fixed` is the point that stays: the middle when the ends turn
/// about it, else the other end, as placing has the press.
///
/// One rule for placing and for dragging an end: the middle line is
/// the one the red shows plainest and the one a plain end drag turns
/// about, and a line already on a step stays there, so a gradient
/// placed with Shift keeps its angle when an end is then dragged with
/// Shift.
///
/// The shape is level along lines square to it in the source. So the
/// middle line's angle on the view is read from the map's derivative
/// there, stepped, and carried back to the source, and the gradient
/// runs square to it from `fixed`. Along that ray the end keeps the
/// pointer's distance from `fixed` *on the view*, as the step always
/// has: a distance in the source would send it far off on the screen
/// under a strong keystone, where a small step on the view is a large
/// turn in the source. With no keystone the map keeps right angles and
/// this is the old step of the gradient's own direction on the view; a
/// keystone does not, and that step would put the line, and the red
/// under it, off the step. With an end fixed, the middle moves with
/// `p` and the direction the stepped line wants moves with it: a few
/// rounds settle both.
fn on_view_step(
    st: &State,
    app: &App,
    fixed: (f32, f32),
    p: (f32, f32),
    about_middle: bool,
) -> (f32, f32) {
    let map = ViewMap::of(st, app);
    let (dx, dy) = (p.0 - fixed.0, p.1 - fixed.1);
    if dx.hypot(dy).is_nan() || dx.hypot(dy) <= f32::EPSILON {
        return p;
    }
    let a = map.to_view(fixed.0, fixed.1);
    let pv = map.to_view(p.0, p.1);
    let reach = (pv.0 - a.0).hypot(pv.1 - a.1);
    if !reach.is_finite() || reach <= f32::EPSILON {
        return p;
    }
    let middle = |q: (f32, f32)| {
        if about_middle {
            fixed
        } else {
            ((fixed.0 + q.0) / 2.0, (fixed.1 + q.1) / 2.0)
        }
    };
    // The middle line's direction on the view, stepped.
    let line = map.direction_on_view(middle(p), (-dy, dx));
    let line = on_angle_step((0.0, 0.0), line);
    let mut q = p;
    for _ in 0..if about_middle { 1 } else { 6 } {
        let Some((lx, ly)) = map.direction_in_source(middle(q), line) else {
            return p;
        };
        // The ray square to the line, on `p`'s side of it, in the
        // source; straight on the view too, as a perspective keeps
        // lines straight, so it leaves `fixed` there in one direction.
        let side = if ly * dx - lx * dy >= 0.0 { 1.0 } else { -1.0 };
        let ray = (ly * side, -lx * side);
        let (ux, uy) = map.direction_on_view(fixed, ray);
        let len = ux.hypot(uy);
        if !len.is_finite() || len <= f32::EPSILON {
            return p;
        }
        // At the pointer's distance, or nearer where that would pass
        // the horizon: the ray's picture ends at its vanishing point.
        let mut t = reach;
        let mut placed = None;
        for _ in 0..40 {
            let s = view_to_source(st, app, a.0 + ux / len * t, a.1 + uy / len * t);
            let (ox, oy) = (s.0 - fixed.0, s.1 - fixed.1);
            let (along, off) = (ox * ray.0 + oy * ray.1, ox * ray.1 - oy * ray.0);
            if s.0.is_finite() && s.1.is_finite() && along > 0.0 && off.abs() <= 1e-3 * along {
                placed = Some(s);
                break;
            }
            t /= 2.0;
        }
        let Some(s) = placed else {
            return p;
        };
        q = s;
    }
    q
}

/// The brush row back on Add when a brush asked for under Subtract put
/// it on Subtract and is now put down, unless the row was moved since.
fn settle_brush_row(st: &mut State, app: &App) {
    if std::mem::take(&mut st.develop.brush_row_cuts) && app.get_brush_op() == Op::Subtract.name() {
        app.set_brush_op(Op::Add.name().into());
    }
}

/// A stroke starting at `at`, as the panel has the brush.
pub(crate) fn stroke_from(app: &App, at: (f32, f32)) -> Stroke {
    let mut stroke = Stroke::new(
        Op::from_name(app.get_brush_op().as_str()).unwrap_or_default(),
        app.get_brush_size().clamp(0.002, 0.5),
        app.get_brush_feather().clamp(0.0, 1.0),
        app.get_brush_flow().clamp(0.0, 1.0),
    );
    stroke.points.push([at.0, at.1]);
    stroke
}

/// A repair tool's press at `at`, in the picture's units: the Fill's
/// stroke painted, made at Generate; another's patch begun at the
/// brush's size, feather and opacity, its stroke under way.
pub(crate) fn repair_pressed(st: &mut State, app: &App, method: RetouchMethod, at: (f32, f32)) {
    if method == RetouchMethod::Fill {
        crate::panel::straight::fill_pressed(st);
        crate::panel::painted::pressed(st, app, at);
        return;
    }
    let patch = Patch {
        id: st.develop.edit.retouch.next_id(),
        method,
        points: vec![[at.0, at.1]],
        radius: app.get_patch_size().clamp(0.002, 0.3),
        feather: app.get_patch_feather().clamp(0.0, 1.0),
        opacity: app.get_patch_opacity().clamp(0.0, 1.0),
        source: None,
        seed: 0,
        remove: false,
        fast: false,
        more: Vec::new(),
    };
    crate::panel::straight::patch_pressed(st, patch.id);
    st.develop.edit.retouch.patches.push(patch);
    let i = st.develop.edit.retouch.patches.len() - 1;
    st.develop.patch_stroke = Some(i);
    app.set_patch(i as i32);
    show_patches(st, &st.develop.edit, app);
    app.window().request_redraw();
}

/// The panel's names for a mask's shapes: the sign of the mode and
/// the kind.
pub(crate) fn component_names(mask: &Mask) -> ModelRc<slint::SharedString> {
    let names: Vec<slint::SharedString> = mask
        .components
        .iter()
        .map(|c| format!("{} {}", c.mode.sign(), c.shape.name()).into())
        .collect();
    ModelRc::new(VecModel::from(names))
}

/// Which of a mask's shapes are switched on, one per row.
pub(crate) fn component_on(mask: &Mask) -> ModelRc<bool> {
    ModelRc::new(VecModel::from(
        mask.components
            .iter()
            .map(|c| c.enabled)
            .collect::<Vec<_>>(),
    ))
}

/// Which of a mask's shapes are inverted, one per row: at a glance
/// beside each, not only the chosen one's.
pub(crate) fn component_invert(mask: &Mask) -> ModelRc<bool> {
    ModelRc::new(VecModel::from(
        mask.components.iter().map(|c| c.invert).collect::<Vec<_>>(),
    ))
}

/// Put the chosen shape's own controls on the panel.
pub(crate) fn show_component(mask: &Mask, app: &App) {
    let i = (app.get_component().max(0) as usize).min(mask.components.len().saturating_sub(1));
    app.set_component(i as i32);
    match mask.components.get(i) {
        Some(c) => {
            let feather = match c.shape {
                Shape::Radial { feather, .. } => Some(feather),
                _ => None,
            };
            app.set_has_feather(feather.is_some());
            app.set_mask_feather(feather.unwrap_or(0.5));
            app.set_mask_curvature(match c.shape {
                Shape::Linear { curvature, .. } => curvature,
                _ => 0.0,
            });
            app.set_object_large(matches!(c.shape, Shape::Object { large: true, .. }));
            show_range(&c.shape, app);
            app.set_component_kind(c.shape.name().into());
            app.set_component_heading(component_heading(mask, i).into());
        }
        None => {
            app.set_has_feather(false);
            app.set_component_kind("".into());
            app.set_component_heading("".into());
        }
    }
}

/// What the chosen shape's card is headed: its kind, and its place
/// among the shapes of that kind, in row order, when there are more.
pub(crate) fn component_heading(mask: &Mask, i: usize) -> String {
    let Some(kind) = mask.components.get(i).map(|c| c.shape.name()) else {
        return String::new();
    };
    let same = |c: &&Component| c.shape.name() == kind;
    if mask.components.iter().filter(same).count() < 2 {
        return kind.to_string();
    }
    let n = mask.components[..=i].iter().filter(same).count();
    format!("{kind} {n}")
}

/// The chosen adjustment's name as the look sections' titles show it:
/// trimmed, and by its place in the list when it has none.
pub(crate) fn heading_name(name: &str, index: usize) -> String {
    match name.trim() {
        "" => tr!("Adjustment {n}", n = index + 1),
        name => name.to_string(),
    }
}

/// How far a depth window's fades reach on their sliders: half the
/// map, as a luminance window's do.
const FADE_MOST: f32 = 0.5;

/// A range shape's window on the panel's sliders; nothing for any
/// other shape.
pub(crate) fn show_range(shape: &Shape, app: &App) {
    match *shape {
        Shape::Luminance {
            low,
            high,
            low_feather,
            high_feather,
        } => {
            app.set_lum_low(low);
            app.set_lum_high(high);
            app.set_lum_low_feather(low_feather);
            app.set_lum_high_feather(high_feather);
        }
        Shape::Depth { .. } => {
            // A window written crossed shows in order, as it is read.
            let Shape::Depth {
                near,
                far,
                near_feather,
                far_feather,
            } = shape.clone().normalized()
            else {
                return;
            };
            app.set_depth_near(near);
            app.set_depth_far(far);
            app.set_depth_near_feather(near_feather);
            app.set_depth_far_feather(far_feather);
        }
        Shape::Color {
            hue,
            width,
            hue_feather,
            chroma,
            chroma_feather,
        } => {
            app.set_range_hue(hue);
            app.set_range_width(width);
            app.set_range_hue_feather(hue_feather);
            app.set_range_chroma(chroma);
            app.set_range_chroma_feather(chroma_feather);
        }
        _ => {}
    }
}

/// The panel's sliders into a range shape of the same kind; any other
/// shape is left as it is.
pub(crate) fn read_range(shape: &mut Shape, app: &App) {
    match shape {
        Shape::Luminance { .. } => {
            let low = app.get_lum_low().clamp(0.0, 1.0);
            *shape = Shape::Luminance {
                low,
                high: app.get_lum_high().clamp(low, 1.0),
                low_feather: app.get_lum_low_feather().clamp(0.0, 1.0),
                high_feather: app.get_lum_high_feather().clamp(0.0, 1.0),
            }
        }
        Shape::Depth { .. } => {
            let near = app.get_depth_near().clamp(0.0, 1.0);
            *shape = Shape::Depth {
                near,
                far: app.get_depth_far().clamp(near, 1.0),
                // As far as their sliders go, as Luminance's do.
                near_feather: app.get_depth_near_feather().clamp(0.0, FADE_MOST),
                far_feather: app.get_depth_far_feather().clamp(0.0, FADE_MOST),
            }
        }
        Shape::Color { .. } => {
            let chroma = app.get_range_chroma().max(0.0);
            *shape = Shape::Color {
                hue: app.get_range_hue().rem_euclid(360.0),
                width: app.get_range_width().clamp(0.0, 360.0),
                hue_feather: app.get_range_hue_feather().clamp(0.0, 180.0),
                chroma,
                chroma_feather: app.get_range_chroma_feather().clamp(0.0, chroma),
            }
        }
        _ => {}
    }
}

/// A learned shape just added, by its button or an Object's first
/// pick, with its model yet to be downloaded ([`drop_fresh`]).
#[derive(Debug, Clone)]
pub(crate) struct FreshLearned {
    /// The adjustment it went into, by id, and its place there.
    id: u64,
    component: usize,
    /// The mask's name before the shape named it.
    name: String,
}

/// The models a shape of `kind` runs on, any one of them enough.
fn models_of(kind: &str) -> &'static [&'static greycard_ai::Model] {
    match kind {
        "Subject" | "Background" => &[&greycard_ai::SUBJECT_WEBGPU, &greycard_ai::SUBJECT],
        "Sky" | "Landscape" => &[&greycard_ai::SKY],
        "Object" => &[&greycard_ai::SAM],
        "Part" => &[&greycard_ai::SAM3],
        _ => &[],
    }
}

/// Every model `shape` could be offered: a Subject's two files, and a
/// Sky's SAM beside its own where the store has the Sky model.
fn offered_for(shape: &Shape) -> &'static [&'static greycard_ai::Model] {
    match shape {
        Shape::Subject {} | Shape::Background {} => {
            &[&greycard_ai::SUBJECT_WEBGPU, &greycard_ai::SUBJECT]
        }
        Shape::Sky { .. } => &[&greycard_ai::SKY, &greycard_ai::SAM],
        Shape::Landscape { .. } => &[&greycard_ai::SKY],
        Shape::Object { large: true, .. } => &[&greycard_ai::SAM_LARGE],
        Shape::Object { .. } => &[&greycard_ai::SAM],
        Shape::Part { .. } => &[&greycard_ai::SAM3],
        _ => &[],
    }
}

/// The just-added shape `st` holds, taken, where an answer about
/// `model` is the one it waits on; else left for its own answer.
pub(crate) fn take_fresh_for(st: &mut State, model: &greycard_ai::Model) -> Option<FreshLearned> {
    let fresh = st.develop.fresh_learned.as_ref()?;
    let ours = st
        .develop
        .edit
        .adjustments
        .iter()
        .find(|a| a.id == fresh.id)
        .and_then(|a| a.mask.components.get(fresh.component))
        .is_some_and(|c| offered_for(&c.shape).iter().any(|m| m.id == model.id));
    ours.then(|| st.develop.fresh_learned.take()).flatten()
}

/// The chosen Object asked of its larger model or its smaller, from the
/// Model row in its card, and the next Object with it. The larger not in
/// the store is asked for even where its download was declined or failed
/// earlier this session: the press asks for it. Whether it is another
/// model than the Object had: the caller then says the view changed.
pub(crate) fn pick_model(st: &mut State, app: &App, large: bool) -> bool {
    if app.get_object_large() == large {
        return false;
    }
    app.set_object_large(large);
    // The edit has it at once, as every press of the mask's own does: a
    // mask is asked for, and its model offered, for a shape it holds.
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    st.develop.edit = edit;
    st.develop.object_large = large;
    let id = greycard_ai::SAM_LARGE.id;
    let missing = |s: &greycard_ai::Store| !s.have(&greycard_ai::SAM_LARGE);
    st.develop.enlarged = None;
    if large && st.develop.store.as_ref().is_some_and(missing) {
        st.sheets.declined.retain(|d| *d != id);
        st.sheets.fetch_failed.retain(|d| *d != id);
        let mask = st
            .develop
            .target
            .and_then(|i| st.develop.edit.adjustments.get(i));
        st.develop.enlarged = mask.map(|a| (a.id, app.get_component().max(0) as usize));
    }
    true
}

/// The download of `model` was declined: where it is the larger one an
/// Object was just asked of, that Object goes back to the smaller, and so
/// does the next. Whether one did: the caller then says the view changed.
pub(crate) fn keep_small(st: &mut State, app: &App, model: &greycard_ai::Model) -> bool {
    if model.id != greycard_ai::SAM_LARGE.id {
        return false;
    }
    st.develop.object_large = false;
    let Some((id, component)) = st.develop.enlarged.take() else {
        return false;
    };
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    st.develop.edit = edit;
    let shape = st
        .develop
        .edit
        .adjustments
        .iter_mut()
        .find(|a| a.id == id)
        .and_then(|a| a.mask.components.get_mut(component))
        .map(|c| &mut c.shape);
    let Some(Shape::Object { large, .. }) = shape else {
        return false;
    };
    *large = false;
    show_edit(st, &st.develop.edit, app, st.develop.target);
    true
}

/// Whether the next Object starts with the larger model: the one last
/// picked, and only where it is here, so a new shape never waits on a
/// download the smaller does not need.
fn starts_large(st: &State) -> bool {
    let have = |s: &greycard_ai::Store| s.have(&greycard_ai::SAM_LARGE);
    st.develop.object_large && st.develop.store.as_ref().is_some_and(have)
}

/// Whether a shape of `kind` has no model in the store to run on. Not
/// with no store at all, where nothing can be downloaded either.
fn model_missing(st: &State, kind: &str) -> bool {
    let models = models_of(kind);
    st.develop
        .store
        .as_ref()
        .is_some_and(|s| !models.is_empty() && !models.iter().any(|m| s.have(m)))
}

/// The buttons say which shapes need a download first: at the start,
/// and whenever the store gains a model or moves.
pub(crate) fn show_missing(st: &State, app: &App) {
    let g = app.global::<crate::MaskModels>();
    g.set_subject_missing(model_missing(st, "Subject"));
    g.set_sky_missing(model_missing(st, "Sky"));
    g.set_object_missing(model_missing(st, "Object"));
    g.set_people_missing(model_missing(st, "Part"));
}

/// A shape's button pressed with its model not in the store: a "Not
/// now" from earlier this session is forgotten, so the press is asked
/// again. The button says a download comes first, and pressing it all
/// the same is asking for one. Not where a model of the kind is here:
/// the faster file declined stays declined.
pub(crate) fn offer_again(st: &mut State, kind: &str) {
    if model_missing(st, kind) {
        let models = models_of(kind);
        st.sheets
            .declined
            .retain(|d| !models.iter().any(|m| m.id == *d));
    }
}

/// The download a just-added learned shape waited on was declined: the
/// shape is taken out again, where it would stay and mask nothing, and
/// an Object's picker with it. The
/// mask stays, under the name it had, as "New mask" leaves one. Only
/// while the shape is the mask's last, as it was added, and only when
/// nothing is left to make it: another model of its kind here, or to be
/// offered next, keeps it (and with `gone`, the runtime declined, not
/// even that). Whether anything went: the caller then says the view
/// changed, once the state is let go.
pub(crate) fn drop_fresh(
    st: &mut State,
    app: &App,
    fresh: Option<FreshLearned>,
    gone: bool,
) -> bool {
    let Some(fresh) = fresh else {
        return false;
    };
    let shape = st
        .develop
        .edit
        .adjustments
        .iter()
        .find(|a| a.id == fresh.id)
        .filter(|a| a.mask.components.len() == fresh.component + 1)
        .map(|a| a.mask.components[fresh.component].shape.clone());
    let Some(shape) = shape.filter(Shape::is_learned) else {
        return false;
    };
    if !gone {
        match step_now(st, &shape) {
            Some(Step::Ask(_)) => return false,
            Some(Step::Offer(..)) => {
                st.develop.fresh_learned = Some(fresh);
                return false;
            }
            _ => {}
        }
    }
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    st.develop.edit = edit;
    let Some(index) = st
        .develop
        .edit
        .adjustments
        .iter()
        .position(|a| a.id == fresh.id)
    else {
        return false;
    };
    let a = &mut st.develop.edit.adjustments[index];
    if a.mask.components.len() != fresh.component + 1
        || !a.mask.components[fresh.component].shape.is_learned()
    {
        return false;
    }
    a.mask.components.remove(fresh.component);
    a.name = fresh.name;
    // An Object's picker still in hand has nothing left to pick for.
    if st
        .develop
        .placing
        .as_ref()
        .is_some_and(|p| p.index == index && p.component == Some(fresh.component))
    {
        st.develop.placing = None;
        app.set_placing("".into());
        crate::panel::deliver::drop_hint(app, st);
    }
    shape_removed(st, fresh.id, fresh.component);
    app.set_component(fresh.component.saturating_sub(1) as i32);
    show_edit(st, &st.develop.edit, app, st.develop.target);
    true
}

/// Whether a shape is made whole by its button, with no drag on the
/// picture: a model's subject, or a range of the picture's own.
fn made_at_once(kind: &str) -> bool {
    matches!(
        kind,
        "Subject" | "Background" | "Sky" | "Luminance" | "Color" | "Depth"
    )
}

/// What the status line says once a shape made at once is in.
fn made_hint(kind: &str) -> String {
    match kind {
        "Subject" => tr!("finding the subject..."),
        "Background" => tr!("finding the background..."),
        "Sky" => tr!("finding the sky..."),
        "Color" => {
            tr!("click a color in the picture to center the window on it; Esc to keep the skin")
        }
        _ => String::new(),
    }
}

/// A mask fresh from "New mask" carries this placeholder until its
/// first shape lands.
fn placeholder_name(id: u64) -> String {
    Adjustment::placeholder_name(id)
}

/// The mask's name once its first shape lands, as `add_adjustment`
/// used to name one made whole ("Subject 3", "Linear 1"): only while
/// it still carries `placeholder_name`'s text, so a mask already
/// renamed by hand is left alone. Says whether it renamed anything,
/// so a caller only refreshes the panel's own copy of the name when
/// it would otherwise go stale.
pub(crate) fn name_first_shape(a: &mut Adjustment, shape_name: &str) -> bool {
    if a.name == placeholder_name(a.id) {
        a.name = format!("{shape_name} {}", a.id);
        true
    } else {
        false
    }
}

/// A shape as it was when a handle was pressed, and which handle.
pub(crate) struct MaskDrag {
    shape: Shape,
    handle: usize,
    /// The handle's place on the view when pressed, logical pixels.
    at: (f32, f32),
    /// Shift at the press, then as each move reads it
    /// (`Shape::dragged_held`).
    held: bool,
}

/// The adjustments baked for the viewport, their brushes' rasters
/// from `rasters`, brought up to their strokes, their learned masks
/// from `learned` where made for the shape as it is; a raster no
/// shape has any more is dropped. Also the learned shapes still
/// wanting their raster. `white` is what their own white balances are
/// made matrices from (`panel::color::local_white_shift`).
pub(crate) fn bake_locals(
    edit: &Edit,
    rasters: &mut HashMap<(u64, usize), Arc<Raster>>,
    learned: &mut HashMap<Key, (Shape, Arc<Raster>)>,
    aspect: f32,
    white: Option<&greycard_edit::WhiteShift>,
) -> (Vec<Local>, Vec<(Key, Shape)>) {
    let mut live = std::collections::HashSet::new();
    let mut wants = Vec::new();
    let locals = edit
        .adjustments
        .iter()
        .take(MAX_LOCALS)
        .map(|a| {
            let rasters = a
                .mask
                .components
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    if c.shape.is_learned() {
                        live.insert((a.id, i));
                        return match learned.get(&(a.id, i)) {
                            Some((s, r)) if *s == c.shape => Some(RasterRef(r.clone())),
                            _ => {
                                // A shape switched off is not worth a
                                // model's seconds; one it already has
                                // is kept, so the switch comes back
                                // without the wait.
                                if c.enabled && prompted(&c.shape) {
                                    wants.push(((a.id, i), c.shape.clone()));
                                }
                                None
                            }
                        };
                    }
                    let Shape::Brush { strokes } = &c.shape else {
                        return None;
                    };
                    live.insert((a.id, i));
                    let raster = rasters
                        .entry((a.id, i))
                        .and_modify(|r| {
                            if r.aspect != aspect {
                                *r = Arc::new(Raster::new(aspect));
                            }
                        })
                        .or_insert_with(|| Arc::new(Raster::new(aspect)));
                    // A copy elsewhere, the renderer's key or the
                    // histogram's, keeps the old version; this one moves
                    // on. Only when the strokes moved: a copy made for
                    // nothing is a new mask to every key, and an idle
                    // frame would draw and read the scopes again forever.
                    if !raster.is_at(strokes) {
                        Arc::make_mut(raster).update(strokes);
                    }
                    Some(RasterRef(raster.clone()))
                })
                .collect();
            Local::of(a, aspect, rasters, white)
        })
        .collect();
    rasters.retain(|k, _| live.contains(k));
    learned.retain(|k, _| live.contains(k));
    (locals, wants)
}

/// The masks of an earlier frame's picture still drawn under its held
/// edit (`develop.held`): its learned rasters and depth map, and the
/// brushes' rasters made for it, apart from the open frame's own.
#[derive(Default)]
pub(crate) struct HeldMasks {
    learned: HashMap<Key, (Shape, Arc<Raster>)>,
    rasters: HashMap<(u64, usize), Arc<Raster>>,
    depth: Option<Arc<greycard_edit::brush::Raster16>>,
}

#[cfg(test)]
impl HeldMasks {
    /// Whether nothing is kept.
    pub(crate) fn is_empty(&self) -> bool {
        self.learned.is_empty() && self.rasters.is_empty() && self.depth.is_none()
    }
}

/// The frame of `file` is held on screen under its edit: the masks
/// made for it are kept with that edit, before another frame's open
/// lets them go (`learned_for`). Another file's, or none, keep nothing.
pub(crate) fn hold_masks(st: &mut State, file: Option<&Path>) {
    let d = &mut st.develop;
    d.held_masks = if file.is_some() && d.learned_of.as_deref() == file {
        HeldMasks {
            learned: d.learned.clone(),
            rasters: HashMap::new(),
            depth: d.depth.clone(),
        }
    } else {
        HeldMasks::default()
    };
}

/// The held edit goes: its masks with it.
pub(crate) fn held_let_go(st: &mut State) {
    st.develop.held = None;
    st.develop.held_masks = HeldMasks::default();
}

/// The baked locals of `edit`, the edit the viewport draws under
/// (`startup::view_edit`), and the learned shapes still wanting their
/// raster. Under the held edit, an earlier frame's picture still drawn,
/// they are baked from the rasters held with it and want nothing: the
/// worker has another frame open, and the open frame's own rasters are
/// not that edit's to drop.
pub(crate) fn bake_drawn(
    st: &mut State,
    edit: &Edit,
    aspect: f32,
    white: Option<&greycard_edit::WhiteShift>,
) -> (Vec<Local>, Vec<(Key, Shape)>) {
    if st.develop.held.is_some() {
        let held = &mut st.develop.held_masks;
        let (mut locals, _) =
            bake_locals(edit, &mut held.rasters, &mut held.learned, aspect, white);
        depth_locals(edit, &mut locals, held.depth.as_ref());
        return (locals, Vec::new());
    }
    // Nothing held: nor are its masks, however the hold went.
    st.develop.held_masks = HeldMasks::default();
    let depth = depth_held(st);
    let d = &mut st.develop;
    let (mut locals, mut wants) = bake_locals(edit, &mut d.rasters, &mut d.learned, aspect, white);
    wants.extend(depth_locals(edit, &mut locals, depth.as_ref()));
    (locals, wants)
}

/// Whether the Depth shape is offered, read again (the Masks tab shown,
/// a model fetched): a model in the store since it was last looked for,
/// fetched or placed by hand, lets the Depth shapes that failed for
/// want of it be asked for again. The offer alone cannot tell: a model
/// listed for download is offered without the file.
pub(crate) fn depth_offered_now(st: &mut State, app: &App) {
    let store = st.develop.store.as_ref();
    let have = store.is_some_and(|s| s.have(&greycard_ai::DEPTH));
    app.set_depth_offered(crate::ai::depth_offered(store));
    if have && !st.develop.depth_in_store {
        let failed: Vec<Key> = st
            .develop
            .masks_failed
            .iter()
            .filter(|(_, (shape, _))| shape.is_depth())
            .map(|(key, _)| *key)
            .collect();
        for key in failed {
            st.develop.masks_failed.remove(&key);
            st.develop.mask_tries.remove(&key);
            st.develop.asked.remove(&key);
        }
    }
    st.develop.depth_in_store = have;
}

/// What of `edit` a depth map for the copy open is to be made for.
pub(crate) fn depth_wanted(st: &State, edit: &Edit) -> crate::ai::DepthFor {
    let turn = st
        .current
        .and_then(|c| st.sidecar_at(c))
        .map_or(0, |s| s.turn);
    let copy = st.develop.learned_version.clone().flatten();
    crate::ai::DepthFor::of(copy, edit, turn)
}

/// The depth map held for the copy open: drawn until the one its lens
/// or turns now want lands, as the learned rasters are under a new
/// base (§522). Only this copy's is ever held: another copy opened
/// lets it go (`learned_anew`), and an answer made for what this copy
/// does not want is not taken (`Outcome::Depth`).
pub(crate) fn depth_held(st: &State) -> Option<Arc<greycard_edit::brush::Raster16>> {
    st.develop.depth.clone()
}

/// The frame's depth map given to the baked `locals` of `edit` whose
/// masks read it, as the export's and the thumbnails' are; and, with
/// none, the first live Depth shape's key to ask the worker for it:
/// one map a frame, so one ask, made for the shape's default window
/// (`Shape::DEPTH`) so its sliders moving ask nothing again.
pub(crate) fn depth_locals(
    edit: &Edit,
    locals: &mut [Local],
    depth: Option<&Arc<greycard_edit::brush::Raster16>>,
) -> Option<(Key, Shape)> {
    for local in locals.iter_mut() {
        local.depth = depth
            .filter(|_| local.mask.reads_depth())
            .map(|d| greycard_render::finish::DepthRef(d.clone()));
    }
    if depth.is_some() {
        return None;
    }
    edit.adjustments.iter().take(MAX_LOCALS).find_map(|a| {
        a.mask
            .components
            .iter()
            .position(|c| c.enabled && c.shape.is_depth())
            .filter(|_| a.enabled)
            .map(|i| ((a.id, i), Shape::DEPTH))
    })
}

/// A refined mask as the window keeps it, and what it was made from.
pub(crate) struct Refined {
    key: RefinedKey,
    raster: Option<RasterRef>,
    /// The first half of it, kept for the mask last made alone, some
    /// eleven megabytes: a drag of its Grow / shrink, Levels, or Fill
    /// gaps works on it, and the shapes are not composed and refined
    /// again at every step.
    edged: Option<Edged>,
}

/// What a refined mask is made from: the mask (a brush's strokes in
/// it, so its raster is not kept here: holding it would have the next
/// stroke's `Arc::make_mut` copy it, and the key miss every frame),
/// its learned shapes' rasters (never changed in place), the picture
/// it is made against (held, so its place cannot be another's), and
/// the exposure and the stops it is shown at.
struct RefinedKey {
    mask: greycard_edit::Mask,
    learned: Vec<Option<RasterRef>>,
    picture: Arc<MaskPicture>,
    /// The frame's depth map its Depth shapes read.
    depth: Option<greycard_render::finish::DepthRef>,
    aspect: u32,
    exposure: u32,
    stops: u32,
}

/// A local's learned shapes' rasters, a brush's left out.
fn learned_of<'a>(local: &'a Local) -> impl Iterator<Item = Option<&'a RasterRef>> + 'a {
    local
        .mask
        .components
        .iter()
        .enumerate()
        .map(|(i, c)| match c.shape {
            Shape::Brush { .. } => None,
            _ => local.rasters.get(i).and_then(|r| r.as_ref()),
        })
}

impl RefinedKey {
    /// Whether `local` refined against `picture` as given would be made
    /// from what this key says but for its Grow / shrink, Levels, and
    /// Fill gaps, which are worked after the rest ([`Edged`]): read off
    /// the local, nothing cloned.
    fn serves_edge(
        &self,
        local: &Local,
        picture: &Arc<MaskPicture>,
        aspect: f32,
        exposure: f32,
        stops: f32,
    ) -> bool {
        Arc::ptr_eq(&self.picture, picture)
            && self.aspect == aspect.to_bits()
            && self.exposure == exposure.to_bits()
            && self.stops == stops.to_bits()
            && edged_alike(&self.mask, &local.mask)
            && self.depth == local.depth
            && self.learned.len() == local.mask.components.len()
            && self
                .learned
                .iter()
                .map(Option::as_ref)
                .eq(learned_of(local))
    }
}

/// Whether two masks are the same but for what is worked after their
/// Refine edge.
fn edged_alike(a: &Mask, b: &Mask) -> bool {
    // Every field by name: a new one is the shapes' or is worked after.
    let Mask {
        components,
        invert,
        refine,
        shift: _,
        levels: _,
        gaps: _,
    } = a;
    (components, invert, refine) == (&b.components, &b.invert, &b.refine)
}

/// The baked `locals` of `edit` reworked where they are
/// (`Mask::is_reworked`), against `picture` (the one on the GPU's, when
/// it is the open frame's own at its turn), at the global `exposure` and
/// shown `stops` over the picture as developed: each made again only
/// when what it is made from changed, so a look slider moved under a
/// refined mask costs nothing. A mask switched off is refined too, since its overlay can
/// still be shown. Without a picture nothing is refined.
pub(crate) fn refine_locals(
    edit: &Edit,
    locals: &mut [Local],
    refined: &mut HashMap<u64, Refined>,
    picture: Option<&Arc<MaskPicture>>,
    aspect: f32,
    exposure: f32,
    stops: f32,
) {
    let ids: Vec<u64> = edit
        .adjustments
        .iter()
        .take(locals.len())
        .map(|a| a.id)
        .collect();
    refined.retain(|id, _| ids.contains(id));
    for (local, id) in locals.iter_mut().zip(ids) {
        let Some(picture) = picture.filter(|_| local.mask.is_reworked()) else {
            refined.remove(&id);
            continue;
        };
        let kept = refined
            .get(&id)
            .filter(|r| r.key.serves_edge(local, picture, aspect, exposure, stops));
        if let Some(r) = kept.filter(|r| r.key.mask == local.mask) {
            local.refined = r.raster.clone();
            continue;
        }
        let mut edged = kept.and_then(|r| r.edged.clone());
        for r in refined.values_mut() {
            r.edged = None;
        }
        local.refine(picture, aspect, exposure, stops, &mut edged);
        let key = RefinedKey {
            mask: local.mask.clone(),
            learned: learned_of(local).map(|r| r.cloned()).collect(),
            picture: picture.clone(),
            depth: local.depth.clone(),
            aspect: aspect.to_bits(),
            exposure: exposure.to_bits(),
            stops: stops.to_bits(),
        };
        refined.insert(
            id,
            Refined {
                key,
                raster: local.refined.clone(),
                edged,
            },
        );
    }
}

/// Whether the drawn picture's refined masks want their picture asked
/// of the worker: an enabled mask of `edit` refines, the drawn develop
/// is the open frame's own at its turn and came without one, and it
/// was not asked for that develop already.
pub(crate) fn picture_wanted(st: &State, edit: &Edit) -> bool {
    greycard_render::refine::refines(edit)
        && crate::panel::viewport::own_develop(st) == Some(0)
        && st.develop.drawn_guide.picture.is_none()
        && !st.develop.drawn_guide.data.is_empty()
        && st.develop.picture_asked != Some(st.develop.drawn_generation)
}

/// Frame `file` is sent to the worker to open: the learned rasters held
/// and the asks still out are another picture's, unless it is the same
/// file again. A raster is keyed by adjustment and component, and a
/// Subject's or a Background's shape is the same on every frame that
/// has one, so a mask copied from one frame to the next (same key, same
/// shape) would otherwise be drawn there with the first frame's raster.
pub(crate) fn learned_for(st: &mut State, file: &Path) {
    if st.develop.learned_of.as_deref() != Some(file) {
        st.develop.learned.clear();
        st.develop.depth = None;
        // The lens blur's map and Show focus's overlay are the frame's
        // too: Pick focus and Show focus wait for the next frame's own.
        st.develop.lens_depth = None;
        st.develop.lens_depth_pending = false;
        st.develop.focus_shown = None;
        st.develop.asked.clear();
        st.develop.masks_failed.clear();
        tries_afresh(st);
        st.develop.fill_engines.clear();
        st.develop.opened_shapes.clear();
        st.develop.learned_of = Some(file.to_path_buf());
    }
}

/// The open frame is sent to the worker under `edit`: its learned
/// shapes are those it opened with, whose masks are made unasked (read
/// from the cache or made on open), and the asks from the rows are let
/// go. A mask made of a shape added or changed since was the user's to
/// ask for, and is said on the status line once made.
pub(crate) fn opened_with(st: &mut State, edit: &Edit) {
    st.develop.opened_shapes = edit
        .adjustments
        .iter()
        .flat_map(|a| {
            a.mask
                .components
                .iter()
                .enumerate()
                .filter(|(_, c)| c.shape.is_learned() || c.shape.is_depth())
                .map(move |(i, c)| ((a.id, i), asked_as(&c.shape)))
        })
        .collect();
    st.develop.sought.clear();
}

/// The shape a component's mask is asked of the worker as: its own, or
/// for a Depth shape the frame's map, made for the default window
/// (`Shape::DEPTH`) whatever its sliders say.
pub(crate) fn asked_as(shape: &Shape) -> Shape {
    if shape.is_depth() {
        Shape::DEPTH
    } else {
        shape.clone()
    }
}

/// Whether an edit of the open frame holds `shape` at `key`, as its
/// mask is asked of the worker (`asked_as`): the panel's, or that of a
/// history or snapshot row of it under the pointer. Not the edit held
/// while an earlier frame's picture is still drawn (`develop.held`):
/// its shapes are that frame's, and a mask asked for them would be made
/// on this frame's picture and taken for one of this frame's own.
pub(crate) fn holds(st: &State, key: Key, shape: &Shape) -> bool {
    std::iter::once(&st.develop.edit)
        .chain(st.develop.peek.as_ref())
        .any(|edit| {
            edit.adjustments
                .iter()
                .find(|a| a.id == key.0)
                .and_then(|a| a.mask.components.get(key.1))
                .is_some_and(|c| asked_as(&c.shape) == *shape)
        })
}

/// Whether the user asked for the mask of `shape` at `key` in this
/// open of its frame: a shape added or changed since it opened, or one
/// asked for again from its row. Not one the frame opened with, nor
/// one the worker made again.
pub(crate) fn sought(st: &State, key: Key, shape: &Shape) -> bool {
    st.develop.sought.contains(&key) || st.develop.opened_shapes.get(&key) != Some(shape)
}

/// Version `version` of the file `learned_for` was given is sent to the
/// worker to open: the asks still out are let go, and every raster held
/// is asked for again. The worker starts every open afresh, and a raster
/// a fill lies over is made on the retouched picture: one the worker no
/// longer knows it gave would not be made again when a fill is drawn
/// over it. The same frame again keeps its rasters drawn until the
/// answers (from the worker's disk slots, no model run) take their
/// place; another version of the file (a virtual copy, with the same
/// adjustment ids) lets them go, since they are another picture's.
pub(crate) fn learned_anew(st: &mut State, version: Option<Arc<str>>) {
    let same = st.develop.learned_version.as_ref() == Some(&version);
    if !same {
        st.develop.learned.clear();
        st.develop.depth = None;
    }
    st.develop.reasks = st.develop.learned.keys().copied().collect();
    st.develop.quiet.clear();
    st.develop.asked.clear();
    st.develop.masks_failed.clear();
    tries_afresh(st);
    st.develop.learned_version = Some(version);
}

/// The learned masks are all asked for afresh (another open, a model or
/// the runtime fetched, a turn): their failures are said again, and
/// each has its tries again.
pub(crate) fn tries_afresh(st: &mut State) {
    st.develop.mask_tries.clear();
    st.develop.retries.clear();
}

/// Whether the ask for `shape` at `key` is a try again of one that
/// failed: said in the log only.
pub(crate) fn is_retry(st: &State, key: Key, shape: &Shape) -> bool {
    st.develop.retries.get(&key) == Some(shape)
}

/// How many times in one open of its frame a learned mask whose run
/// failed is asked for again.
pub(crate) const MASK_TRIES: u8 = 3;

/// A develop of the open frame landed: the learned masks whose runs
/// failed on it are asked for again (by the next `ask_for`), since what
/// failed them may have passed: nothing developed yet, the card short
/// of the model, or a model's error. Each at most [`MASK_TRIES`] times
/// an open, so one that can never be made is not run at every develop;
/// each try is logged with the failure it follows.
pub(crate) fn failed_ask_again(st: &mut State) {
    let file = st.develop.learned_of.clone();
    let mut again: Vec<Key> = st
        .develop
        .masks_failed
        .iter()
        .filter(|(key, (shape, of))| *of == file && st.develop.asked.get(key) == Some(shape))
        .map(|(key, _)| *key)
        .collect();
    again.sort();
    for key in again {
        let (tries, why) = st.develop.mask_tries.entry(key).or_default();
        if *tries >= MASK_TRIES {
            continue;
        }
        *tries += 1;
        tracing::info!(
            "mask: asking again for the mask at {key:?} after a develop landed, try {tries} of {MASK_TRIES}; it failed: {why}"
        );
        if let Some((shape, _)) = st.develop.masks_failed.remove(&key) {
            st.develop.retries.insert(key, shape);
        }
        st.develop.asked.remove(&key);
    }
}

/// Whether the learned mask of `shape` at `key` failed for good in this
/// open of its frame: every try spent, so it draws as nothing until it
/// is asked for again ([`ask_again`]).
///
/// A Depth shape reads the frame's one map, asked by the first live
/// Depth shape: every Depth shape's row says so when that ask failed.
pub(crate) fn failed_for_good(st: &State, key: Key, shape: &Shape) -> bool {
    let spent = |key: &Key, s: &Shape, of: &Option<std::path::PathBuf>| {
        *of == st.develop.learned_of
            && st
                .develop
                .mask_tries
                .get(key)
                .is_some_and(|(tries, _)| *tries >= MASK_TRIES)
            && *s == asked_as(shape)
    };
    if shape.is_depth() {
        return st
            .develop
            .masks_failed
            .iter()
            .any(|(k, (s, of))| spent(k, s, of));
    }
    st.develop
        .masks_failed
        .get(&key)
        .is_some_and(|(s, of)| spent(&key, s, of))
}

/// Which of the chosen mask's shapes in `edit` failed for good, one per
/// row of its list. Set only when they change: a fresh model tears the
/// rows down, and the focus on one with them.
pub(crate) fn show_failed(st: &State, app: &App, edit: &Edit) {
    let failed: Vec<bool> = st
        .develop
        .target
        .and_then(|i| edit.adjustments.get(i))
        .map(|a| {
            a.mask
                .components
                .iter()
                .enumerate()
                .map(|(i, c)| failed_for_good(st, (a.id, i), &c.shape))
                .collect()
        })
        .unwrap_or_default();
    if !app.get_shape_failed().iter().eq(failed.iter().copied()) {
        app.set_shape_failed(ModelRc::new(VecModel::from(failed)));
    }
}

/// Whether the mask of `shape` at `key` is asked of the worker and not
/// yet answered: its model is at work, and until it answers the shape
/// draws as nothing. Not one that failed, which its row's warning says;
/// nor a quiet ask, a raster drawn meanwhile asked for again or a try
/// again of one that failed, which the user is shown nothing of.
///
/// A Depth shape reads the frame's one map, asked by the first live
/// Depth shape: every Depth shape waits while that ask is out.
pub(crate) fn pending(st: &State, key: Key, shape: &Shape) -> bool {
    let d = &st.develop;
    let out = |key: &Key| !d.masks_failed.contains_key(key) && !d.quiet.contains(key);
    if shape.is_depth() {
        return d.asked.iter().any(|(k, s)| s.is_depth() && out(k));
    }
    d.asked
        .get(&key)
        .is_some_and(|s| *s == asked_as(shape) && out(&key))
}

/// Whether a model is at work for the open frame: a mask asked for and
/// not yet answered (as [`pending`] has it), or the picture looked over
/// for the Landscape button or the People menu. The status line's bar
/// runs while one is.
pub(crate) fn finding(st: &State) -> bool {
    let d = &st.develop;
    d.asked
        .keys()
        .any(|key| !d.masks_failed.contains_key(key) && !d.quiet.contains(key))
        || (d.landscape_pending.is_some() && d.landscape_asked)
        || (d.part_pending.is_some() && d.people_asked)
}

/// Which of `edit`'s shapes wait on their model, where they are listed:
/// one per row of the chosen mask's shapes, one per mask of the list (a
/// mask waits while a shape of it does, which its row says with its
/// shapes folded away or another mask chosen), and the status line's
/// bar. Set only when they change, as the failed rows are.
pub(crate) fn show_pending(st: &State, app: &App, edit: &Edit) {
    let of_mask = |a: &Adjustment| -> Vec<bool> {
        a.mask
            .components
            .iter()
            .enumerate()
            .map(|(i, c)| pending(st, (a.id, i), &c.shape))
            .collect()
    };
    let shapes = st
        .develop
        .target
        .and_then(|i| edit.adjustments.get(i))
        .map(of_mask)
        .unwrap_or_default();
    let masks: Vec<bool> = edit
        .adjustments
        .iter()
        .map(|a| of_mask(a).contains(&true))
        .collect();
    if !app.get_shape_pending().iter().eq(shapes.iter().copied()) {
        app.set_shape_pending(ModelRc::new(VecModel::from(shapes)));
    }
    if !app
        .get_adjustment_pending()
        .iter()
        .eq(masks.iter().copied())
    {
        app.set_adjustment_pending(ModelRc::new(VecModel::from(masks)));
    }
    let finding = finding(st);
    if app.get_masks_finding() != finding {
        app.set_masks_finding(finding);
    }
}

/// The mask at `key` that failed for good is asked for again from its
/// row: the next draw asks for it once, as the user's own ask, not a
/// quiet try again, so it shows once made and a failure is said. Its
/// tries stay spent, so that failure flags its row at once.
///
/// A Depth shape's asks again the frame's map, whichever Depth shape's
/// ask it failed on.
pub(crate) fn ask_again(st: &mut State, key: Key) {
    let mut keys = vec![key];
    let depth = st
        .develop
        .edit
        .adjustments
        .iter()
        .find(|a| a.id == key.0)
        .and_then(|a| a.mask.components.get(key.1))
        .is_some_and(|c| c.shape.is_depth());
    if depth {
        keys.extend(
            st.develop
                .masks_failed
                .iter()
                .filter(|(k, (s, _))| **k != key && s.is_depth())
                .map(|(k, _)| *k),
        );
    }
    for key in keys {
        st.develop.sought.insert(key);
        st.develop.masks_failed.remove(&key);
        st.develop.retries.remove(&key);
        st.develop.asked.remove(&key);
    }
}

/// Shape `removed` of the mask `id` went: what is kept by its row (a
/// [`Key`]) follows the shapes after it down a row, and its own goes, so
/// a raster, an ask, or a failure is never another shape's.
pub(crate) fn shape_removed(st: &mut State, id: u64, removed: usize) {
    let row = |(a, i): Key| {
        if a != id || i < removed {
            Some((a, i))
        } else if i == removed {
            None
        } else {
            Some((a, i - 1))
        }
    };
    fn shift<V>(map: &mut HashMap<Key, V>, row: impl Fn(Key) -> Option<Key>) {
        *map = map
            .drain()
            .filter_map(|(k, v)| row(k).map(|k| (k, v)))
            .collect();
    }
    let d = &mut st.develop;
    shift(&mut d.learned, row);
    shift(&mut d.rasters, row);
    shift(&mut d.asked, row);
    shift(&mut d.masks_failed, row);
    shift(&mut d.mask_tries, row);
    shift(&mut d.retries, row);
    shift(&mut d.part_asks, row);
    shift(&mut d.opened_shapes, row);
    d.quiet = d.quiet.drain().filter_map(row).collect();
    d.sought = d.sought.drain().filter_map(row).collect();
    d.reasks = d.reasks.drain().filter_map(row).collect();
}

/// The status line while the first Whole person of a session loads the
/// Subject model for its edge.
pub(crate) fn edge_loading() -> String {
    tr!("finding the whole person; loading Subject for its edge takes a few seconds the first time")
}

/// The rasters kept drawn across a reopen that are to be asked for
/// again now: those of shapes still held and switched on. Each stays in
/// `reasks` until its ask is sent, so one switched off at the reopen,
/// or waiting on its model, is asked for when it can be.
pub(crate) fn reasks_due(st: &State) -> Vec<(Key, Shape)> {
    let mut due: Vec<_> = st
        .develop
        .reasks
        .iter()
        .filter_map(|&key| {
            let c = st
                .develop
                .edit
                .adjustments
                .iter()
                .find(|a| a.id == key.0)
                .and_then(|a| a.mask.components.get(key.1))
                .filter(|c| c.enabled)?;
            let (held, _) = st.develop.learned.get(&key)?;
            (c.shape == *held).then(|| (key, held.clone()))
        })
        .collect();
    due.sort_by_key(|(k, _)| *k);
    due
}

/// The mask of `shape` at `key` was asked for. A raster kept across a
/// reopen, asked for again as it is held, is answered quietly: its
/// answer replaces it without showing the overlay. Any other ask, the
/// user's own, is not, even for a key a quiet one was waiting on.
pub(crate) fn mask_sent(st: &mut State, key: Key, shape: &Shape) {
    let held = st
        .develop
        .learned
        .get(&key)
        .is_some_and(|(s, _)| s == shape);
    let retry = is_retry(st, key, shape);
    if (st.develop.reasks.remove(&key) && held) || retry {
        st.develop.quiet.insert(key);
    } else {
        st.develop.quiet.remove(&key);
    }
}

/// The step for `shape` as the window would take it now: what the
/// store has, the providers, the session's declines and failed
/// fetches, and whether the sheet is free for an offer.
pub(crate) fn step_now(st: &State, shape: &Shape) -> Option<Step> {
    let store = st.develop.store.as_ref();
    // Cached: the first ask opens a `wgpu::Instance` to name the
    // adapter and every one after reads and parses providers.json,
    // neither of which belongs on the render path this runs from.
    step(
        shape,
        |m: &greycard_ai::Model| store.is_some_and(|s| s.have(m)),
        crate::ai::providers(),
        &st.sheets.declined,
        &st.sheets.fetch_failed,
        st.sheets.fetch.is_none() && !st.sheets.fetching,
        |_: &greycard_ai::Model| store.is_some_and(crate::ai::subject_original_failed_on_webgpu),
    )
}

/// The learned shapes of `edit` the window would ask for at once as
/// it opens the frame, each with the model its step names: sent with
/// the open, so those made already come with its first picture. One
/// whose step is an offer or a wait is left out, and asked for (or
/// offered) after the picture as before.
pub(crate) fn asks_at_open(st: &State, edit: &Edit) -> Vec<(Key, &'static greycard_ai::Model)> {
    let mut asks = Vec::new();
    for a in edit.adjustments.iter().take(MAX_LOCALS) {
        for (i, c) in a.mask.components.iter().enumerate() {
            if !c.enabled || !c.shape.is_learned() || !prompted(&c.shape) {
                continue;
            }
            if let Some(Step::Ask(model)) = step_now(st, &c.shape) {
                asks.push(((a.id, i), model));
            }
        }
    }
    asks
}

/// Ask the worker for the learned masks wanted and not yet asked for;
/// where the model is not in the store, offer to fetch it. Only those
/// of the open frame's own edit ([`holds`]): just after another frame
/// is chosen, the draw bakes the last frame's edit over its picture
/// still on screen, and wants its masks, which the worker would make
/// on the frame it has open now.
pub(crate) fn ask_for(st: &mut State, app: &App, mut wants: Vec<(Key, Shape)>) {
    wants.retain(|(key, shape)| {
        let own = holds(st, *key, shape);
        if !own {
            tracing::debug!(
                "mask: the drawn edit's {} at {key:?} is not the open frame's; not asked",
                shape.name()
            );
        }
        own
    });
    for want in reasks_due(st) {
        if !wants.iter().any(|(k, _)| *k == want.0) {
            wants.push(want);
        }
    }
    for (key, shape) in wants {
        if st.develop.asked.get(&key) == Some(&shape) {
            continue;
        }
        let store = st.develop.store.clone();
        let have = |m: &greycard_ai::Model| store.as_ref().is_some_and(|s| s.have(m));
        let providers = crate::ai::providers();
        let original_failed_on_webgpu = |_: &greycard_ai::Model| {
            store
                .as_ref()
                .is_some_and(crate::ai::subject_original_failed_on_webgpu)
        };
        let sheet_free = st.sheets.fetch.is_none() && !st.sheets.fetching;
        let Some(next) = step_now(st, &shape) else {
            continue;
        };
        if let Step::Ask(model) = next {
            // The model is here and the runtime is not, but can be
            // fetched: that is offered first, and the mask is asked
            // for once it lands.
            if crate::panel::assets::runtime_first(
                st,
                app,
                crate::panel::assets::AfterRuntime::Nothing,
            ) {
                continue;
            }
            // A try again of one that failed says nothing until it
            // is made (the log has it).
            let retry = is_retry(st, key, &shape);
            if let Shape::Part { route, .. } = &shape
                && crate::ai::parts_on_cpu()
                && !retry
            {
                app.set_status(crate::ai::part_on_cpu(route).into());
            }
            WORKER.with(|w| {
                if let Some(w) = &*w.borrow() {
                    w.send(Job::Mask {
                        key,
                        shape: shape.clone(),
                        model: Some(model),
                    });
                }
            });
            mask_sent(st, key, &shape);
            // A Whole person goes ahead with SAM's edge; asked for from
            // the menu just now, the Subject model its finer edge runs
            // is offered beside it, once. The first with Subject in the
            // store loads it, some seconds: said.
            if crate::ai::takes_subject_edge(&shape) {
                if !st.sheets.edge_loaded
                    && !retry
                    && (have(&greycard_ai::SUBJECT) || have(&greycard_ai::SUBJECT_WEBGPU))
                {
                    app.set_status(edge_loading().into());
                }
                let due = std::mem::take(&mut st.sheets.edge_offer_due);
                if let Some(subject) = edge_offer(
                    &shape,
                    have,
                    providers,
                    &st.sheets.declined,
                    &st.sheets.fetch_failed,
                    due && !st.sheets.edge_declined && sheet_free,
                    original_failed_on_webgpu,
                ) {
                    crate::panel::assets::offer_edge(st, app, subject);
                }
            }
            st.develop.asked.insert(key, shape);
        } else if let Step::Offer(model, falls_back) = next {
            offer_model(st, app, model, falls_back);
        }
    }
}

/// A model's fetch failed: remember it, so a Subject turns to the
/// original, and say what happened. The status line to show.
pub(crate) fn fetch_failed(
    failed: &mut Vec<&'static str>,
    id: &'static str,
    name: &str,
    message: &str,
) -> String {
    if !failed.contains(&id) {
        failed.push(id);
    }
    if id == greycard_ai::SUBJECT_WEBGPU.id {
        tr!(
            "the GPU Subject model could not be fetched ({message}); the original is offered instead",
            message = message
        )
    } else {
        let short = name.split(',').next().unwrap_or(name);
        tr!(
            "{name} could not be fetched: {message}",
            name = short,
            message = message
        )
    }
}

/// A tool has gone in hand: the mask shows while its shape is placed.
/// The toggle as it was comes back once the tool is down
/// ([`tool_down`]), unless it is thrown meanwhile, when the choice
/// stands.
pub(crate) fn tool_in_hand(st: &mut State, app: &App) {
    if st.develop.show_mask_kept.is_none() {
        st.develop.show_mask_kept = Some(app.get_show_mask());
    }
    app.set_show_mask(true);
}

/// Whether the chosen mask has no edit yet, by the panel's look: until
/// it changes the picture, the red is all there is to see of it.
fn unedited(st: &State, app: &App) -> bool {
    st.develop.target.is_some() && crate::panel::edit::read_look(app) == Look::default()
}

/// The tool is down: the toggle as it was before [`tool_in_hand`]
/// comes back, unless the mask has no edit yet, where the red the tool
/// put up stays, with Show mask on to say so. The toggle and its key
/// take it down as ever, and the first move of a look slider does
/// ([`look_edited`]).
pub(crate) fn tool_down(st: &mut State, app: &App) {
    if st.develop.placing.is_some() {
        return;
    }
    let Some(was) = st.develop.show_mask_kept.take() else {
        return;
    };
    if !unedited(st, app) {
        app.set_show_mask(was);
    }
}

/// The chosen mask shows while it has no edit yet: a shape made at
/// once by its button or found by a model has come into it, as one a
/// tool placed does ([`tool_down`]), or it was just made or chosen. One
/// with an edit leaves the toggle as it is.
pub(crate) fn shape_landed(st: &mut State, app: &App) {
    if unedited(st, app) {
        st.develop.show_mask_kept = None;
        app.set_show_mask(true);
    }
}

/// Whatever is in hand on the picture put down: a shape being placed,
/// a part's picking, a repair tool, and a dropper. The one owner of
/// the picture's pointer tool: Esc and `stop-placing` come here, and
/// every tool taken up comes here first, so that two are never in
/// hand at once (the viewport gives a dropper the press over the
/// others). The crop's tools are the Crop tab's alone, and a tab
/// change puts the rest down. Whether a develop is due: the
/// defringe's dropper had its pass off so it could see the fringes,
/// and putting it down puts the pass back.
#[must_use]
pub(crate) fn put_down(st: &mut State, app: &App) -> bool {
    settle_brush_row(st, app);
    if st.develop.placing.take().is_some() || st.develop.choosing.is_some() {
        app.set_placing("".into());
        crate::panel::deliver::drop_hint(app, st);
    }
    crate::panel::parts::dismissed(st);
    crate::panel::parts::stopped(st);
    // A repair tool put down mid-stroke: the patch the press began
    // goes with it, never developed, and none is left chosen.
    if let Some(i) = st.develop.patch_stroke.take()
        && i < st.develop.edit.retouch.patches.len()
    {
        st.develop.edit.retouch.patches.remove(i);
        app.set_patch(-1);
    }
    if st.develop.retouching.take().is_some() {
        app.set_retouch_mode("".into());
        crate::panel::deliver::drop_hint(app, st);
        crate::panel::retouch::show_patches(st, &st.develop.edit, app);
    }
    crate::panel::viewport::dropper_down(st, app)
}

/// The panel's target moved from `was`: a dropper taken up for that
/// mask goes with it, as a shape in hand does, and any other whose
/// button the panel no longer shows. Whether a develop is due
/// ([`crate::panel::viewport::dropper_down`]).
#[must_use]
fn dropper_retargeted(st: &mut State, app: &App, was: Option<usize>) -> bool {
    if was.is_some() && was != st.develop.target {
        crate::panel::viewport::dropper_down(st, app)
    } else {
        crate::panel::viewport::dropper_off_panel(st, app)
    }
}

/// A panel control has changed with a mask chosen. Show mask follows
/// the mask's edit, as Lightroom's overlay does: a look slider moved
/// off its default turns it off, so the edit is seen, and the last one
/// put back, the mask with no edit again, turns it on. Between those
/// the toggle and its key are the user's, and what they set stands
/// until the next such move. Shape and range controls leave the look
/// as it was and so leave the overlay alone.
///
/// Every look change that leaves an edit hides it, not only the first:
/// the toggle turned on by hand is for a look, and the next drag hides
/// it again. A tool in hand has its kept toggle dropped, so the tool
/// going down does not bring the overlay back over the edit.
///
/// The Opacity is not a look slider here: it leaves the overlay as it
/// is, edit or none, since the overlay is as strong as the Opacity and
/// so shows what the slider does (issue 471).
pub(crate) fn look_edited(st: &mut State, app: &App) {
    let now = crate::panel::edit::read_look(app);
    let before = st.develop.look_seen.borrow_mut().replace(now.clone());
    let Some(before) = before.filter(|_| st.develop.target.is_some()) else {
        return;
    };
    if before == now {
        return;
    }
    let show = now == Look::default();
    if app.get_show_mask() != show {
        app.set_show_mask(show);
    }
    st.develop.show_mask_kept = None;
}

/// Whether the panel's edit asks for a detail plane the shown develop
/// did not come with: a mask's Texture, Clarity, Structure, Dehaze, or
/// Sharpen moved off zero (or its section, its adjustment, or a shape
/// switched on under one) where no mask asked for that plane before,
/// or a range shape put in under a Detail section that does something,
/// whose picture from before that section the develop hands on.
/// Its amounts are the finish's and need no develop; a plane does. One no longer
/// asked for is left where it is until the next develop.
/// A plane already asked for and on its way counts as there, so a
/// slider dragged on while that develop runs asks for no second one;
/// the asking is recorded here.
pub(crate) fn detail_asks(st: &mut State, app: &App) -> bool {
    let wants = read_edit(app, &st.develop.edit, st.develop.target).detail_wants();
    let (has, asked) = (st.develop.planes_wants, st.develop.planes_asked);
    let coming = greycard_edit::DetailWants {
        texture: has.texture || asked.texture,
        clarity: has.clarity || asked.clarity,
        haze: has.haze || asked.haze,
        structure: has.structure || asked.structure,
        sharpen: has.sharpen || asked.sharpen,
        sample: has.sample || asked.sample,
    };
    if coming.covers(&wants) {
        return false;
    }
    st.develop.planes_asked = wants;
    true
}

/// How far the pointer moves, in the masks' units, before a stroke
/// takes another point: a texel of the raster.
pub(crate) const MIN_STEP: f32 = 1.0 / greycard_edit::brush::RASTER_WIDTH as f32;

/// What the status line says while a tool is in hand.
pub(crate) fn placing_hint(kind: &str) -> String {
    match kind {
        // A brush is in hand for as long as it is the chosen shape,
        // and says nothing: there is nothing to finish.
        "Brush" => String::new(),
        "Object" => tr!("click to add, right-click to exclude, or drag a box; Esc to finish"),
        "Sky" => tr!("click to add sky, right-click to remove; Esc to finish"),
        // Some Linux desktops take Alt and a drag to move the window,
        // and leave Ctrl+Alt alone. The handles take either.
        "Linear" if cfg!(target_os = "linux") => {
            tr!(
                "drag to place, then drag an end line to move it (Alt or Ctrl+Alt for both) or the ring to rotate"
            )
        }
        "Linear" => {
            tr!(
                "drag to place, then drag an end line to move that end (Alt for both) or the ring to rotate"
            )
        }
        _ => tr!("drag to place"),
    }
}

/// Whether Pick on a sky takes the tool in hand, and what the status
/// line says: on a frame the gate found no sky in there is nothing to
/// correct (a click cannot add a sky the model does not see: the gate
/// is the rule that must never fail); without SAM a click that adds
/// sky does nothing, and a right click still takes what is not sky out.
pub(crate) fn sky_pick(no_sky: bool, have_sam: bool) -> Result<String, String> {
    if no_sky {
        Err(tr!("no sky found in this picture"))
    } else if !have_sam {
        Ok(tr!(
            "right-click to remove sky (adding needs the Object model); Esc to finish"
        ))
    } else {
        Ok(placing_hint("Sky"))
    }
}

/// After a shape made at once: its word on the status line, and for a
/// color range the dropper in hand, so the next click on the picture
/// centers the window. Called with the state let go of, since putting
/// a dropper in hand puts any other tool down.
fn arm_range_pick(app: &App, state: &Shared, kind: &str) {
    if kind != "Color" {
        app.set_status(made_hint(kind).into());
        return;
    }
    if app.get_picking() != "Range" {
        app.invoke_pick_started("Range".into());
    }
    crate::panel::deliver::show_hint(app, &mut state.borrow_mut(), &made_hint(kind));
}

/// The mask painted over the picture: the one whose row is under the
/// pointer, whatever Show mask says, else the chosen one while Show
/// mask is on and the mask is switched on, so turning a mask off shows
/// at once. Its weight is the one the view already computes for every
/// mask, so a hover asks for no develop.
pub(crate) fn shown_mask(app: &App, target: Option<usize>) -> Option<usize> {
    let lit = usize::try_from(app.get_mask_lit())
        .ok()
        .filter(|_| app.get_panel_tab() == "Masks");
    let on = |i: &usize| app.get_adjustment_on().row_data(*i).unwrap_or(true);
    lit.or(target.filter(|i| app.get_show_mask() && on(i)))
}

/// A brush's raster as everything its strokes touched: what it paints
/// and what it cuts, together. A brush that only takes away would show
/// nothing on its own. One with no cut is itself. Kept by the raster
/// it was made from, so a hover uploads it once and not at every frame.
fn touched(raster: RasterRef) -> RasterRef {
    thread_local! {
        static KEPT: std::cell::RefCell<Option<(RasterRef, RasterRef)>> =
            const { std::cell::RefCell::new(None) };
    }
    if raster.0.cut().is_none() {
        return raster;
    }
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((of, both)) = &*kept
            && *of == raster
        {
            return both.clone();
        }
        let data = raster
            .0
            .data()
            .iter()
            .zip(raster.0.cut().unwrap_or_default())
            .map(|(&paint, &cut)| paint.max(cut))
            .collect();
        let both = RasterRef(Arc::new(Raster::from_data(
            raster.0.aspect,
            raster.0.width,
            data,
        )));
        *kept = Some((raster, both.clone()));
        both
    })
}

/// The shape whose row is under the pointer in the chosen mask's list,
/// for the view to paint alone: a mask of that one shape, added, with
/// no look and a whole Opacity, put after `locals`, and its place
/// there. It shows whether Show mask is on or off, as a hovered mask's
/// row does ([`shown_mask`]). A brush shows all it touched
/// ([`touched`]). None with no shape's row under the pointer, outside
/// the Masks tab, or with `locals` already full.
pub(crate) fn lit_shape(
    app: &App,
    target: Option<usize>,
    locals: &mut Vec<Local>,
) -> Option<usize> {
    let shape = usize::try_from(app.get_shape_lit())
        .ok()
        .filter(|_| app.get_panel_tab() == "Masks")?;
    let of = locals.get(target?)?;
    let component = of.mask.components.get(shape)?.clone();
    if locals.len() >= MAX_LOCALS {
        return None;
    }
    let alone = Local {
        baked: crate::finish::Baked::of(&Look::default()),
        mask: Mask {
            components: vec![Component {
                mode: Mode::Add,
                enabled: true,
                ..component
            }],
            ..Default::default()
        },
        aspect: of.aspect,
        enabled: true,
        opacity: 1.0,
        rasters: vec![of.rasters.get(shape).cloned().flatten().map(touched)],
        refined: None,
        depth: of.depth.clone(),
    };
    locals.push(alone);
    Some(locals.len() - 1)
}

/// Keep the brush tool armed while a brush component is selected on the Masks
/// tab, and disarm it when switching away to another shape or mask.
fn brush_follows_choice(state: &Shared, app: &App) {
    let mut st = state.borrow_mut();
    let chosen = usize::try_from(app.get_component()).ok();
    let on_brush = app.get_panel_tab() == "Masks"
        && st
            .develop
            .target
            .and_then(|i| st.develop.edit.adjustments.get(i))
            .zip(chosen)
            .and_then(|(a, c)| a.mask.components.get(c))
            .is_some_and(|c| c.shape.is_brush());
    let held = st
        .develop
        .placing
        .as_ref()
        .map(|p| (p.kind.is_brush(), p.component));
    match (on_brush, held) {
        (true, Some((true, Some(c)))) if Some(c) == chosen => {}
        (true, None | Some((true, _))) if st.develop.choosing.is_none() => {
            settle_brush_row(&mut st, app);
            put_tool_down(&mut st, app);
            drop(st);
            app.invoke_add_shape("Brush".into(), Mode::Add.name().into());
        }
        (false, Some((true, _))) => {
            settle_brush_row(&mut st, app);
            put_tool_down(&mut st, app);
        }
        _ => {}
    }
}

/// Disarm any active mask placement tool, clear its status hint, and stop
/// any pending AI mask pick. Call before mutating mask/component indices.
fn put_tool_down(st: &mut State, app: &App) {
    if st.develop.placing.take().is_some() || st.develop.choosing.is_some() {
        app.set_placing("".into());
        crate::panel::deliver::drop_hint(app, st);
    }
    crate::panel::parts::stopped(st);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    pins::install(app);
    // A mask's or a patch's row under the pointer or left: the view
    // drawn again with it lit or not.
    {
        let app_weak = app.as_weak();
        app.on_lit_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                app.window().request_redraw();
            }
        });
    }
    // The mask toggle thrown by hand while a tool is in hand: that
    // choice stands once the tool is down.
    {
        let state = state.clone();
        app.on_show_mask_toggled(move || {
            state.borrow_mut().develop.show_mask_kept = None;
        });
    }
    // Local adjustments: the panel edits one look at a time. A switch
    // of target keeps the old target's look from the panel first; a
    // new adjustment is drawn in the viewport as a shape.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_target_changed(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // A brush, an object or a sky left in hand keeps taking
            // strokes and picks into the mask it was armed for
            // (`placing.index`), not whichever this switches to: put
            // it down first, as leaving the Masks tab already does.
            if st.develop.placing.take().is_some() || st.develop.choosing.take().is_some() {
                app.set_placing("".into());
                crate::panel::deliver::drop_hint(&app, &mut st);
            }
            st.develop.part_pending = None;
            crate::panel::landscape::stopped(&mut st);
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            let was = st.develop.target;
            app.set_shape_lit(-1);
            let target = (i > 0).then(|| i as usize - 1);
            st.develop.target = target.filter(|&t| t < st.develop.edit.adjustments.len());
            let develop = dropper_retargeted(&mut st, &app, was);
            app.set_component(0);
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
            shape_landed(&mut st, &app);
            crate::panel::parts::rearm(&mut st, &app);
            drop(st);
            if develop {
                app.invoke_develop_changed();
            }
            app.window().request_redraw();
            brush_follows_choice(&state, &app);
        });
    }
    // A tab: away from Masks the global look is what the panel edits
    // and no shape is being placed; away from Retouch no tool is in hand.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_tab_changed(move |tab| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // A slider held as the tab switches (its key pressed over
            // the drag) has gone with the tab.
            crate::panel::edit::hold_dropped(&app);
            // A develop tab reached in culling is the way out of it,
            // on to that tab.
            if st.culling.cull.is_some() {
                leave_cull(&mut st, &app, &worker, None);
                app.set_panel_tab(tab.clone());
            } else if crate::panel::cull::leave_developed(&mut st, &app) {
                app.set_panel_tab(tab.clone());
            }
            // The model placed in the store since start shows the button.
            if tab == "Masks" {
                depth_offered_now(&mut st, &app);
            }
            crate::panel::edit::full_when_due(&mut st, &app, &worker);
            let was = st.develop.target;
            if tab != "Masks" {
                put_tool_down(&mut st, &app);
                if st.develop.target.is_some() {
                    let edit = read_edit(&app, &st.develop.edit, st.develop.target);
                    st.develop.edit = edit;
                    st.develop.target = None;
                    app.set_component(0);
                    show_edit(&st, &st.develop.edit, &app, None);
                }
            }
            if tab != "Retouch" && st.develop.retouching.take().is_some() {
                app.set_retouch_mode("".into());
                // What the Fill painted waits, unseen, for its return;
                // the sliders go back to what they now edit.
                crate::panel::retouch::show_patches(&st, &st.develop.edit, &app);
                crate::panel::deliver::drop_hint(&app, &mut st);
            }
            // A dropper goes as they do: off a tab without its button,
            // and with the mask it was taken up for.
            let develop = dropper_retargeted(&mut st, &app, was);
            // Back on Masks with a Part on this picture asking which
            // person: its mask chosen, and the picking armed.
            let asking = (tab == "Masks")
                .then(|| crate::panel::parts::asking_mask(&st))
                .flatten();
            drop(st);
            if develop {
                app.invoke_develop_changed();
            }
            if let Some(i) = asking {
                app.set_panel_tab(tab.clone());
                app.invoke_target_changed(i as i32 + 1);
            }
            app.window().request_redraw();
        });
    }
    // A mask on its own, with no shape yet: the single way to start
    // one now that a shape is chosen afterward, from the one "Add a
    // shape" row the chosen mask always shows.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_new_mask(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if st.develop.edit.adjustments.len() >= MAX_LOCALS {
                app.set_status(
                    tr!("at most {n} adjustment" | "at most {n} adjustments" % MAX_LOCALS).into(),
                );
                return;
            }
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            let id = st.develop.edit.next_id();
            st.develop.edit.adjustments.push(Adjustment {
                id,
                name: placeholder_name(id),
                enabled: true,
                mask: Mask {
                    components: Vec::new(),
                    invert: false,
                    ..Default::default()
                },
                look: Look::default(),
                opacity: 1.0,
            });
            let was = st.develop.target;
            st.develop.target = Some(st.develop.edit.adjustments.len() - 1);
            st.develop.fresh_mask = Some(id);
            if st.develop.placing.take().is_some() {
                app.set_placing("".into());
            }
            let develop = dropper_retargeted(&mut st, &app, was);
            app.set_component(0);
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
            shape_landed(&mut st, &app);
            drop(st);
            if develop {
                app.invoke_develop_changed();
            }
            app.invoke_view_changed();
        });
    }
    // A shape added to the chosen adjustment's mask, joined by the
    // mode asked; a shape taken out of it; the chosen shape; a name.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_add_shape(move |kind, mode| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            settle_brush_row(&mut st, &app);
            let Some(index) = st.develop.target else {
                return;
            };
            offer_again(&mut st, kind.as_str());
            if app.get_placing() == kind && app.get_placing_into() {
                st.develop.placing = None;
                app.set_placing("".into());
                crate::panel::deliver::drop_hint(&app, &mut st);
                return;
            }
            let chosen = app.get_component().max(0) as usize;
            let sky_chosen = kind == "Sky"
                && st
                    .develop
                    .edit
                    .adjustments
                    .get(index)
                    .and_then(|a| a.mask.components.get(chosen))
                    .is_some_and(|c| matches!(c.shape, Shape::Sky { .. }));
            // A mask's first shape is always Add: there is nothing
            // before it to join, take from or intersect with, and the
            // Add/Subtract/Intersect row is left over from a shape
            // added to some other mask earlier.
            let first_shape = st
                .develop
                .edit
                .adjustments
                .get(index)
                .is_some_and(|a| a.mask.components.is_empty());
            let joined = if first_shape {
                Mode::Add
            } else {
                Mode::from_name(mode.as_str()).unwrap_or_default()
            };
            if made_at_once(kind.as_str()) && !sky_chosen {
                let edit = read_edit(&app, &st.develop.edit, st.develop.target);
                st.develop.edit = edit;
                let Some(a) = st.develop.edit.adjustments.get_mut(index) else {
                    return;
                };
                let (id, name) = (a.id, a.name.clone());
                let shape = Shape::of_kind(kind.as_str());
                a.mask.components.push(Component {
                    shape: shape.clone(),
                    mode: joined,
                    invert: false,
                    enabled: true,
                });
                name_first_shape(a, kind.as_str());
                let which = a.mask.components.len() - 1;
                // Its model still to be downloaded: declined, the shape
                // goes again (`drop_fresh`).
                st.develop.fresh_learned = (shape.is_learned()
                    && matches!(step_now(&st, &shape), Some(Step::Offer(..))))
                .then_some(FreshLearned {
                    id,
                    component: which,
                    name,
                });
                st.develop.fresh_mask = None;
                st.develop.placing = None;
                app.set_placing("".into());
                app.set_component(which as i32);
                show_edit(&st, &st.develop.edit, &app, st.develop.target);
                shape_landed(&mut st, &app);
                drop(st);
                app.invoke_view_changed();
                arm_range_pick(&app, &state, kind.as_str());
                return;
            }
            // A brush chosen in the list takes more strokes rather
            // than a new brush beside it; an object or a sky more picks.
            let component = st
                .develop
                .edit
                .adjustments
                .get(index)
                .and_then(|a| a.mask.components.get(chosen))
                .filter(|c| {
                    (kind == "Brush" && c.shape.is_brush())
                        || (kind == "Object" && matches!(c.shape, Shape::Object { .. }))
                        || (kind == "Sky" && matches!(c.shape, Shape::Sky { .. }))
                })
                .map(|_| chosen);
            // Picks on a sky: none on a frame the gate found no sky in,
            // and only negative ones without SAM; the status line says
            // which rather than leaving clicks to do nothing.
            let mut hint = placing_hint(kind.as_str());
            if let Some(c) = component
                && kind == "Sky"
            {
                let id = st.develop.edit.adjustments.get(index).map(|a| a.id);
                let no_sky = id
                    .and_then(|id| st.develop.learned.get(&(id, c)))
                    .is_some_and(|(_, r)| r.data().iter().all(|&v| v == 0));
                let have_sam = st
                    .develop
                    .store
                    .as_ref()
                    .is_some_and(|s| s.have(&greycard_ai::SAM));
                match sky_pick(no_sky, have_sam) {
                    Ok(h) => hint = h,
                    Err(why) => {
                        app.set_status(why.into());
                        return;
                    }
                }
            }
            // The shape taken up: whatever else was in hand (a
            // dropper above all, which the viewport would give the
            // press to) goes down first.
            let develop = put_down(&mut st, &app);
            // A brush's strokes take from the mask by its own row, so a
            // new one asked for under Subtract is a brush joined by Add
            // with that row on Subtract: one row, one meaning. Any other
            // shape asked for, or the brush put down, puts the row back
            // (`settle_brush_row`), so the next brush asked for under
            // Add adds.
            let joined = if kind == "Brush" && component.is_none() && joined == Mode::Subtract {
                app.set_brush_op(Op::Subtract.name().into());
                st.develop.brush_row_cuts = true;
                Mode::Add
            } else {
                joined
            };
            st.develop.placing = Some(Placing {
                kind: Shape::of_kind(kind.as_str()),
                mode: joined,
                from: (0.0, 0.0),
                index,
                component,
                boxed: false,
                right: false,
                held: false,
                drawn: Vec::new(),
            });
            tool_in_hand(&mut st, &app);
            app.set_placing_into(true);
            app.set_placing(kind.clone());
            crate::panel::deliver::show_hint(&app, &mut st, &hint);
            drop(st);
            if develop {
                app.invoke_develop_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_stop_placing(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let develop = put_down(&mut st, &app);
            drop(st);
            if develop {
                app.invoke_develop_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_delete_shape_at(move |c| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(i) = st.develop.target else {
                return;
            };
            // A brush, an object or a sky in hand has its
            // `placing.component` shifted by the remove below: put it
            // down first, as deleting a mask does, rather than let a
            // later stroke land in the shape that slid into its place.
            put_tool_down(&mut st, &app);
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            let c = c.max(0) as usize;
            if let Some(a) = st.develop.edit.adjustments.get_mut(i)
                && c < a.mask.components.len()
            {
                a.mask.components.remove(c);
                let id = a.id;
                shape_removed(&mut st, id, c);
            }
            app.set_component(c.saturating_sub(1) as i32);
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
            drop(st);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_shape_toggled(move |c| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(i) = st.develop.target else {
                return;
            };
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            if let Some(shape) = st
                .develop
                .edit
                .adjustments
                .get_mut(i)
                .and_then(|a| a.mask.components.get_mut(c.max(0) as usize))
            {
                shape.enabled = !shape.enabled;
            }
            // Only the one list this touches, as the shape's invert
            // does: the whole panel's `show_edit` makes the rows anew,
            // and the row under the pointer would lose its hover, and
            // the shape its light on the picture, at the press.
            if let Some(a) = st.develop.edit.adjustments.get(i) {
                app.set_component_on(component_on(&a.mask));
            }
            drop(st);
            app.invoke_view_changed();
        });
    }
    // A learned shape that failed for good, asked for again from the
    // warning in its row.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_retry_shape(move |c| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(id) = st
                .develop
                .target
                .and_then(|i| st.develop.edit.adjustments.get(i))
                .map(|a| a.id)
            else {
                return;
            };
            let key = (id, c.max(0) as usize);
            tracing::info!("mask: asking again for the mask at {key:?}, from its row");
            ask_again(&mut st, key);
            show_failed(&st, &app, &st.develop.edit);
            drop(st);
            app.window().request_redraw();
        });
    }
    // The Model row in an Object's card.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_object_model_picked(move |large| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let moved = pick_model(&mut state.borrow_mut(), &app, large);
            if moved {
                app.invoke_view_changed();
            }
        });
    }
    // A shape's own invert, beside it in its row rather than only in
    // the card of whichever shape happens to be chosen.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_invert_shape_toggled(move |c| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(i) = st.develop.target else {
                return;
            };
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            if let Some(component) = st
                .develop
                .edit
                .adjustments
                .get_mut(i)
                .and_then(|a| a.mask.components.get_mut(c.max(0) as usize))
            {
                component.invert = !component.invert;
            }
            // Only the one list this touches, not the whole panel's
            // `show_edit`: that rebuilds `component-names` as a fresh
            // model every time, which tears down the shapes list's
            // rows (the row just given keyboard focus among them) even
            // though not one of their names or their count changed.
            if let Some(a) = st.develop.edit.adjustments.get(i) {
                app.set_shape_invert(component_invert(&a.mask));
            }
            drop(st);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_adjustment_toggled(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            if let Some(a) = st.develop.edit.adjustments.get_mut(i.max(0) as usize) {
                a.enabled = !a.enabled;
            }
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
            drop(st);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_component_changed(move |c| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // The old shape's controls go to it first.
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            app.set_component(c);
            if let Some(a) = st
                .develop
                .target
                .and_then(|i| st.develop.edit.adjustments.get(i))
            {
                show_component(&a.mask, &app);
            }
            crate::panel::parts::rearm(&mut st, &app);
            drop(st);
            brush_follows_choice(&state, &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_renamed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            show_names(&edit, &app);
            if let Some((i, a)) = st
                .develop
                .target
                .and_then(|i| Some((i, edit.adjustments.get(i)?)))
            {
                app.set_target_name(heading_name(&a.name, i).into());
            }
            drop(st);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_delete_adjustment(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(i) = st.develop.target else {
                return;
            };
            // A brush, an object or a sky left in hand has its
            // `placing.index` shifted out from under it by the
            // remove below — put it down first rather than let a
            // later stroke or pick land in whatever mask slid into
            // its place.
            put_tool_down(&mut st, &app);
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            if i < st.develop.edit.adjustments.len() {
                st.develop.edit.adjustments.remove(i);
            }
            st.develop.target = None;
            show_edit(&st, &st.develop.edit, &app, None);
            drop(st);
            app.invoke_view_changed();
        });
    }
    // The mask list's menu. Duplicate mask: the mask copied just below
    // itself and chosen, one step of the history on its own, the
    // panel's state before it recorded first. Its learned rasters go
    // with it, so a model is not run again for what it has.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_mask_duplicated(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if st.develop.edit.adjustments.len() >= MAX_LOCALS {
                app.set_status(
                    tr!("at most {n} adjustment" | "at most {n} adjustments" % MAX_LOCALS).into(),
                );
                return;
            }
            // As a delete: a tool in hand keeps the index it was armed
            // for, which the insert below shifts.
            put_tool_down(&mut st, &app);
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit.clone();
            crate::panel::edit::save_edit(&mut st, edit);
            let Some(at) = st.develop.edit.duplicate_mask(i.max(0) as usize) else {
                return;
            };
            let (from, to) = (
                st.develop.edit.adjustments[at - 1].id,
                st.develop.edit.adjustments[at].id,
            );
            let carried: Vec<_> = st
                .develop
                .learned
                .iter()
                .filter(|((id, _), _)| *id == from)
                .map(|(&(_, c), v)| ((to, c), v.clone()))
                .collect();
            st.develop.learned.extend(carried);
            st.develop.fresh_mask = None;
            st.develop.target = Some(at);
            app.set_component(0);
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
            let edit = st.develop.edit.clone();
            crate::panel::edit::save_edit(&mut st, edit);
            crate::panel::history::show_history(&st, &app);
            drop(st);
            app.invoke_view_changed();
        });
    }
    // Copy mask: that mask alone onto the mask clipboard, as the panel
    // has it.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_mask_copied(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // The open frame's masks wait on its shape (§724): a paste
            // would lay one over another frame unturned.
            if let Some(c) = st.current
                && crate::panel::browser::waits_on_shape(
                    &mut st,
                    &app,
                    c,
                    "its mask was not copied",
                )
            {
                return;
            }
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            let Some(id) = edit.adjustments.get(i.max(0) as usize).map(|a| a.id) else {
                return;
            };
            let name = st
                .current
                .map(|c| crate::panel::sync::frame_name(&st, c))
                .unwrap_or_default();
            st.sheets.mask_clipboard = crate::clipboard::MaskClip::copy(&edit, id, name);
            app.set_mask_held(st.sheets.mask_clipboard.is_some());
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_place_pressed(move |x, y, right| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // A repair: a spot here, a stroke if the pointer travels.
            if let Some(method) = st.develop.retouching {
                let at = view_to_source(&st, &app, x, y);
                repair_pressed(&mut st, &app, method, at);
                return;
            }
            // A person picked for a part.
            if let Some(changed) = crate::panel::parts::pressed(&mut st, &app, x, y) {
                drop(st);
                if changed {
                    app.invoke_view_changed();
                }
                return;
            }
            let Some(mut placing) = st.develop.placing.take() else {
                return;
            };
            let at = view_to_source(&st, &app, x, y);
            // The panel's look goes to its target before the new one
            // takes the panel.
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            // Another stroke of a brush already placed, or another
            // pick for an object.
            if let Some(c) = placing.component
                && let Some(shape) = st
                    .develop
                    .edit
                    .adjustments
                    .get_mut(placing.index)
                    .and_then(|a| a.mask.components.get_mut(c))
                    .map(|c| &mut c.shape)
            {
                match shape {
                    Shape::Brush { strokes } => strokes.push(stroke_from(&app, at)),
                    Shape::Object { picks, .. } | Shape::Sky { picks } => picks.push(Pick {
                        pos: [at.0, at.1],
                        positive: !right,
                    }),
                    _ => {}
                }
                placing.from = at;
                placing.boxed = false;
                placing.right = right;
                st.develop.placing = Some(placing);
                app.window().request_redraw();
                return;
            }
            let mode = placing.mode;
            let large = starts_large(&st);
            let shape = match &placing.kind {
                Shape::Linear { .. } => Shape::Linear {
                    from: [at.0, at.1],
                    to: [at.0, at.1],
                    curvature: 0.0,
                },
                Shape::Radial { feather, .. } => Shape::Radial {
                    center: [at.0, at.1],
                    radius: [0.0, 0.0],
                    angle: 0.0,
                    feather: *feather,
                },
                // The brush row says what the stroke does to the mask:
                // a Subtract takes away whatever the shapes before it
                // gave, so a first stroke needs nothing done to it.
                Shape::Brush { .. } => Shape::Brush {
                    strokes: vec![stroke_from(&app, at)],
                },
                Shape::Object { .. } => Shape::Object {
                    picks: vec![Pick {
                        pos: [at.0, at.1],
                        positive: !right,
                    }],
                    boxes: Vec::new(),
                    large,
                },
                s @ (Shape::Subject {}
                | Shape::Background {}
                | Shape::Sky { .. }
                | Shape::Landscape { .. }
                | Shape::Part { .. }
                | Shape::Luminance { .. }
                | Shape::Color { .. }
                | Shape::Depth { .. }
                | Shape::Unknown) => s.clone(),
            };
            let component = Component {
                shape,
                mode,
                invert: false,
                enabled: true,
            };
            let Some(a) = st.develop.edit.adjustments.get_mut(placing.index) else {
                app.set_placing("".into());
                return;
            };
            // Named only once it lands (`on_place_released`): a press
            // that turns out to be nothing placed must not have
            // renamed the mask on its way to being taken back.
            let (id, name) = (a.id, a.name.clone());
            let placed = component.shape.clone();
            a.mask.components.push(component);
            let which = a.mask.components.len() - 1;
            // An Object's first pick with its model still to be
            // downloaded: declined, the shape goes again
            // (`drop_fresh`), as one made by its button does.
            st.develop.fresh_learned = (placed.is_learned()
                && matches!(step_now(&st, &placed), Some(Step::Offer(..))))
            .then_some(FreshLearned {
                id,
                component: which,
                name,
            });
            placing.component = Some(which);
            placing.from = at;
            placing.boxed = false;
            placing.right = right;
            placing.held = app.get_place_shift();
            app.set_component(which as i32);
            st.develop.placing = Some(placing);
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_place_dragged(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let mut st = state.borrow_mut();
            let at = view_to_source(&st, &app, x, y);
            if crate::panel::painted::dragged(&mut st, at, MIN_STEP * 4.0) {
                app.window().request_redraw();
                return;
            }
            if let Some(i) = st.develop.patch_stroke {
                if let Some(p) = st.develop.edit.retouch.patches.get_mut(i)
                    && p.points
                        .last()
                        .is_none_or(|l| (at.0 - l[0]).hypot(at.1 - l[1]) > MIN_STEP * 4.0)
                {
                    p.points.push([at.0, at.1]);
                }
                app.window().request_redraw();
                return;
            }
            // Shift as this move read it: a hold taken or let go in the
            // drag acts from here on.
            let shift = app.get_place_shift();
            if let Some(p) = st.develop.placing.as_mut() {
                p.held = shift;
            }
            let Some((from, index, which, held)) = st
                .develop
                .placing
                .as_ref()
                .and_then(|p| Some((p.from, p.index, p.component?, p.held)))
            else {
                return;
            };
            // The middle button held in the drag: a gradient held as
            // Shift holds it, a stroke straight from its press.
            let line = app.get_place_line();
            let held = held || line;
            // Shift's step, measured on the view.
            let stepped = if held {
                on_view_step(&st, &app, from, at, false)
            } else {
                at
            };
            let st = &mut *st;
            let Some(placing) = st.develop.placing.as_mut() else {
                return;
            };
            let Some(component) = st
                .develop
                .edit
                .adjustments
                .get_mut(index)
                .and_then(|a| a.mask.components.get_mut(which))
            else {
                return;
            };
            match &mut component.shape {
                Shape::Linear { to, .. } => {
                    *to = [stepped.0, stepped.1];
                }
                Shape::Radial { radius, .. } => {
                    let r = [
                        (at.0 - from.0).abs().max(MIN_RADIUS),
                        (at.1 - from.1).abs().max(MIN_RADIUS),
                    ];
                    *radius = if held { [r[0].max(r[1]); 2] } else { r };
                }
                Shape::Brush { strokes } => {
                    // Straight: the press and here, stamped between
                    // at the brush's spacing as any two points are.
                    if line {
                        if let Some(stroke) = strokes.last_mut() {
                            stroke.points.truncate(1);
                            stroke.points.push([at.0, at.1]);
                        }
                    // A point once the pointer has moved a texel.
                    } else if let Some(stroke) = strokes.last_mut()
                        && stroke
                            .points
                            .last()
                            .is_none_or(|l| (at.0 - l[0]).hypot(at.1 - l[1]) > MIN_STEP)
                    {
                        stroke.points.push([at.0, at.1]);
                    }
                }
                // A press that travels is a box, not a pick; a right
                // press stays the pick it made, however the hand moves.
                Shape::Object { picks, boxes, .. } => {
                    if placing.right {
                        return;
                    }
                    if placing.boxed {
                        if let Some(b) = boxes.last_mut() {
                            b[1] = [at.0, at.1];
                        }
                    } else if (at.0 - from.0).hypot(at.1 - from.1) > MIN_RADIUS {
                        picks.pop();
                        boxes.push([[from.0, from.1], [at.0, at.1]]);
                        placing.boxed = true;
                    }
                }
                Shape::Subject {}
                | Shape::Background {}
                | Shape::Sky { .. }
                | Shape::Landscape { .. }
                | Shape::Part { .. }
                | Shape::Luminance { .. }
                | Shape::Color { .. }
                | Shape::Depth { .. }
                | Shape::Unknown => {}
            }
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_place_released(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // A Fill's stroke stays painted; nothing is made yet.
            if crate::panel::painted::released(&mut st, &app) {
                return;
            }
            if st.develop.patch_stroke.take().is_some() {
                // The spot or stroke just finished does not stay
                // selected: the sliders and the wheel go back to
                // setting the brush for the next repair, not resizing
                // the one just drawn. A deliberate click on it in the
                // list selects it again.
                app.set_patch(-1);
                show_patches(&st, &st.develop.edit, &app);
                WORKER.with(|w| {
                    if let Some(w) = &*w.borrow() {
                        develop_soon(&mut st, state.clone(), w.clone(), app.as_weak());
                    }
                });
                return;
            }
            let Some(mut placing) = st.develop.placing.take() else {
                return;
            };
            let Some(which) = placing.component else {
                // A release with no press to it.
                st.develop.placing = Some(placing);
                return;
            };
            // A brush stays in hand for the next stroke; a dab is a
            // stroke. An object or a sky stays in hand for the next pick.
            if placing.kind.is_brush()
                || matches!(placing.kind, Shape::Object { .. } | Shape::Sky { .. })
            {
                // A stroke, a pick or a box is never nothing placed:
                // the mask it landed in is never taken back for it,
                // and is named for it now if it is still nameless —
                // the panel's own name, the list and the heading
                // refreshed with it, or the next `read_edit` copies
                // the panel's now-stale text straight back over it.
                // Only on the stroke that actually renames it, or
                // every later stroke in the same brush would rebuild
                // the shapes list (and the focus in it) for nothing.
                st.develop.fresh_mask = None;
                let named = st
                    .develop
                    .edit
                    .adjustments
                    .get_mut(placing.index)
                    .is_some_and(|a| name_first_shape(a, placing.kind.name()));
                if named {
                    show_edit(&st, &st.develop.edit, &app, st.develop.target);
                }
                // The stroke let go, for Shift's next click to go on
                // from.
                if let Some(Shape::Brush { strokes }) = st
                    .develop
                    .edit
                    .adjustments
                    .get(placing.index)
                    .and_then(|a| a.mask.components.get(which))
                    .map(|c| &c.shape)
                    && let Some(last) = strokes.last()
                {
                    placing.drawn.push(last.clone());
                }
                placing.boxed = false;
                placing.right = false;
                st.develop.placing = Some(placing);
                drop(st);
                app.invoke_view_changed();
                return;
            }
            app.set_placing("".into());
            // A press without a drag makes nothing.
            let drawn = st
                .develop
                .edit
                .adjustments
                .get(placing.index)
                .and_then(|a| a.mask.components.get(which))
                .is_some_and(|c| match c.shape {
                    Shape::Linear { from, to, .. } => {
                        (to[0] - from[0]).hypot(to[1] - from[1]) > MIN_RADIUS
                    }
                    Shape::Radial { radius, .. } => {
                        radius[0] > MIN_RADIUS || radius[1] > MIN_RADIUS
                    }
                    Shape::Brush { .. }
                    | Shape::Subject {}
                    | Shape::Background {}
                    | Shape::Sky { .. }
                    | Shape::Landscape { .. }
                    | Shape::Object { .. }
                    | Shape::Part { .. }
                    | Shape::Luminance { .. }
                    | Shape::Color { .. }
                    | Shape::Depth { .. }
                    | Shape::Unknown => true,
                });
            if drawn {
                st.develop.fresh_mask = None;
                let named = st
                    .develop
                    .edit
                    .adjustments
                    .get_mut(placing.index)
                    .is_some_and(|a| name_first_shape(a, placing.kind.name()));
                if named {
                    // The panel's own name, the list and the heading:
                    // left stale, the next `read_edit` (any later
                    // action) would copy the panel's old text straight
                    // back over the name just given here.
                    show_edit(&st, &st.develop.edit, &app, st.develop.target);
                }
                app.set_status("".into());
            } else if let Some(a) = st.develop.edit.adjustments.get_mut(placing.index)
                && which < a.mask.components.len()
            {
                a.mask.components.remove(which);
                // Only the one mask "New mask" left with nothing in
                // it, taking back the shape it was about to take its
                // name and its "Add" from, goes with it — and only
                // while it is still exactly as "New mask" left it: no
                // shape landed (or once did), no look moved, its name
                // still the placeholder, its own Invert still off, and
                // nothing under it moved, Opacity included.
                // Any one of those is deliberate work on this mask,
                // never taken back for an unrelated abandoned drag.
                let id = a.id;
                let fresh = a.mask.components.is_empty()
                    && a.look == Look::default()
                    && a.name == placeholder_name(id)
                    && !a.mask.invert
                    && !a.mask.is_reworked()
                    && a.opacity == 1.0
                    && st.develop.fresh_mask == Some(id);
                if fresh {
                    st.develop.edit.adjustments.remove(placing.index);
                    st.develop.target = None;
                    st.develop.fresh_mask = None;
                    show_edit(&st, &st.develop.edit, &app, None);
                } else {
                    app.set_component(which.saturating_sub(1) as i32);
                    show_edit(&st, &st.develop.edit, &app, st.develop.target);
                }
                app.set_status(tr!("nothing placed").into());
            }
            drop(st);
            app.invoke_view_changed();
        });
    }
    // A shape's handles: the shape as it was when pressed, moved by the
    // pointer's travel since; release records the edit.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_mask_grabbed(move |handle, held| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // Sync panel sliders before snapshotting the shape so an unsaved
            // Feather change is not reverted by a handle drag.
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            st.develop.edit = edit;
            let Some(shape) = st
                .develop
                .target
                .and_then(|i| st.develop.edit.adjustments.get(i))
                .and_then(|a| a.mask.components.get(app.get_component().max(0) as usize))
                .map(|c| c.shape.clone())
            else {
                return;
            };
            let handle = handle.max(0) as usize;
            let Some(&(u, v)) = shape.handles().get(handle) else {
                return;
            };
            let at = source_to_view(&st, &app, u, v);
            st.develop.mask_drag = Some(MaskDrag {
                shape,
                handle,
                at,
                held,
            });
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_mask_dragged(move |_, dx, dy, alt, shift| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let mut st = state.borrow_mut();
            // Shift as this move read it: a hold taken or let go in the
            // drag acts from here on, the press's read its start.
            if let Some(d) = st.develop.mask_drag.as_mut() {
                d.held = shift;
            }
            let Some((shape, handle, at, held)) = st
                .develop
                .mask_drag
                .as_ref()
                .map(|d| (d.shape.clone(), d.handle, d.at, d.held))
            else {
                return;
            };
            let p = view_to_source(&st, &app, at.0 + dx, at.1 + dy);
            // A linear gradient's end moves alone, its far end held,
            // so one edge stays pinned while the fade lengthens. Alt
            // spreads it about its center instead. Read from the
            // press-time shape either way, so nothing drifts or
            // accumulates from one move to the next. Toggling Alt
            // mid-drag keeps the dragged end under the pointer, though
            // the far end jumps between its press-time and mirrored
            // spots.
            // Shift holds it as placing does.
            let moved = if held {
                shape.dragged_held(handle, p, alt, |a, q| on_view_step(&st, &app, a, q, !alt))
            } else if alt {
                shape.dragged_free(handle, p)
            } else {
                shape.dragged(handle, p)
            };
            let which = app.get_component().max(0) as usize;
            if let Some(c) = st
                .develop
                .target
                .and_then(|i| st.develop.edit.adjustments.get_mut(i))
                .and_then(|a| a.mask.components.get_mut(which))
            {
                // Keep the Feather slider synced with feather handle drags so
                // `read_edit` on the next frame does not revert the drag.
                if let Shape::Radial { feather, .. } = &moved {
                    app.set_mask_feather(*feather);
                }
                c.shape = moved;
            }
            app.window().request_redraw();
        });
    }
    // A shape's body: a press there takes hold of the whole, as its
    // center handle does. Read in the masks' units, so the zoom, the
    // pan and the crop are all in `view_to_source`, and the body is
    // the painted shape's own, not the outline's drawing of it. Only on
    // the picture: the grey around it pans, as the mask paints nothing
    // there. Asked by the cursor on every move, so a borrow held
    // elsewhere reads as off the body rather than panicking. The third
    // argument is only the viewport's dependency on the drawn handles.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_mask_body_at(move |x, y, _| {
            let Some(app) = app_weak.upgrade() else {
                return false;
            };
            let Ok(st) = state.try_borrow() else {
                return false;
            };
            let Some(shape) = st
                .develop
                .target
                .and_then(|i| st.develop.edit.adjustments.get(i))
                .and_then(|a| a.mask.components.get(app.get_component().max(0) as usize))
                .map(|c| &c.shape)
            else {
                return false;
            };
            view_on_picture(&st, &app, x, y)
                && shape.on_body(view_to_source(&st, &app, x, y), source_aspect(&st))
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_mask_dropped(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if state.borrow_mut().develop.mask_drag.take().is_some() {
                app.invoke_view_changed();
            }
        });
    }
}

pub(crate) mod pins;

#[cfg(test)]
mod tests;
