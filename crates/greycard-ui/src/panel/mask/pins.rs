//! On-canvas pins for the active mask's shapes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use greycard_edit::Edit;
use greycard_edit::brush::Raster;
use greycard_edit::mask::Shape;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ai::Key;
use crate::panel::viewport::{ViewMap, source_known};
use crate::{App, MaskPin, MasksState, PinIcon, State};

/// A learned shape's raster, held weakly so it is not kept alive, and its
/// computed centroid in mask units. A raster made again is a new
/// allocation, which the weak handle tells from the old one even when
/// the allocator gives it the same address.
type Middle = (Weak<Raster>, Option<(f32, f32)>);

/// How far apart, in mask units across the picture's width, the pins of
/// shapes with no place of their own sit along the top.
const LOOSE_STEP: f32 = 0.06;
/// How many such pins sit in a row before the next row starts.
const LOOSE_PER_ROW: usize = 15;

thread_local! {
    /// Backing model for `MasksState.pins`.
    static PINS: Rc<VecModel<MaskPin>> = Rc::new(VecModel::default());
    /// Cached centroids for learned-shape rasters so they are not recomputed every frame.
    static MIDDLES: RefCell<HashMap<Key, Middle>> = RefCell::new(HashMap::new());
}

/// Attach the shared pin model to `MasksState.pins`.
pub(crate) fn install(app: &App) {
    app.global::<MasksState>()
        .set_pins(ModelRc::from(PINS.with(Rc::clone)));
}

/// Compute the alpha-weighted centroid of `raster` in mask coordinates, or `None` if empty.
fn middle_of(raster: &Raster) -> Option<(f32, f32)> {
    let (w, h) = (raster.width, raster.height);
    if w == 0 || h == 0 {
        return None;
    }
    let (mut sx, mut sy, mut n) = (0.0f64, 0.0f64, 0.0f64);
    for (y, row) in raster.data().chunks_exact(w).enumerate() {
        for (x, &v) in row.iter().enumerate() {
            if v > 0 {
                let v = f64::from(v);
                sx += v * (x as f64 + 0.5);
                sy += v * (y as f64 + 0.5);
                n += v;
            }
        }
    }
    (n > 0.0).then_some((
        (sx / n / w as f64) as f32,
        (sy / n / h as f64) as f32 * raster.aspect,
    ))
}

/// Return the anchor position for component `c` of mask `id` in mask
/// coordinates, or `None` for shapes without a spatial anchor (ranges, the
/// whole frame, or pending learned shapes), which [`show_pins`] places
/// along the top edge.
fn place_of(st: &State, id: u64, c: usize, shape: &Shape) -> Option<(f32, f32)> {
    match shape {
        Shape::Linear { from, to, .. } => Some(((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0)),
        Shape::Radial { center, .. } => Some((center[0], center[1])),
        Shape::Brush { strokes } => strokes
            .iter()
            .find_map(|s| s.points.first())
            .map(|p| (p[0], p[1])),
        Shape::Luminance { .. }
        | Shape::Color { .. }
        | Shape::Depth { .. }
        | Shape::FillFrame {}
        | Shape::Unknown => None,
        Shape::Subject { .. }
        | Shape::Background { .. }
        | Shape::Sky { .. }
        | Shape::Landscape { .. }
        | Shape::Object { .. }
        | Shape::Part { .. } => {
            let (_, raster) = st.develop.learned.get(&(id, c))?;
            MIDDLES.with(|m| {
                let mut m = m.borrow_mut();
                match m.get(&(id, c)) {
                    Some((held, at)) if std::ptr::eq(held.as_ptr(), Arc::as_ptr(raster)) => *at,
                    _ => {
                        let at = middle_of(raster);
                        m.insert((id, c), (Arc::downgrade(raster), at));
                        at
                    }
                }
            })
        }
    }
}

/// The icon a shape's pin shows.
fn icon_of(shape: &Shape) -> PinIcon {
    match shape {
        Shape::Linear { .. } => PinIcon::Linear,
        Shape::Radial { .. } => PinIcon::Radial,
        Shape::Brush { .. } => PinIcon::Brush,
        Shape::Subject { .. } => PinIcon::Subject,
        Shape::Background { .. } => PinIcon::Background,
        Shape::Sky { .. } => PinIcon::Sky,
        Shape::Landscape { .. } => PinIcon::Landscape,
        Shape::Object { .. } => PinIcon::Object,
        Shape::Luminance { .. } => PinIcon::Luminance,
        Shape::Color { .. } => PinIcon::Color,
        Shape::FillFrame {} => PinIcon::FillFrame,
        Shape::Part { .. } | Shape::Depth { .. } | Shape::Unknown => PinIcon::People,
    }
}

/// Sync `MasksState.pins` for the currently selected mask. Hidden when the
/// source size is unknown, crop mode is active, another tab is open, or a
/// non-brush placement tool is active.
pub(crate) fn show_pins(st: &State, app: &App, edit: &Edit) {
    let model = PINS.with(Rc::clone);
    let mask = st
        .develop
        .target
        .filter(|_| {
            source_known(st)
                && !app.get_crop_mode()
                // A brush taking more strokes is in hand for as long
                // as it is chosen: its pins stay, to choose another by.
                && st
                    .develop
                    .placing
                    .as_ref()
                    .is_none_or(|p| p.kind.is_brush() && p.component.is_some())
                && app.get_panel_tab() == "Masks"
        })
        .and_then(|i| edit.adjustments.get(i));
    let Some(a) = mask else {
        crate::panel::startup::sync_rows(&model, Vec::new());
        return;
    };
    // Centroids of learned shapes that are gone are dropped.
    MIDDLES.with(|m| {
        m.borrow_mut().retain(|key, (held, _)| {
            held.strong_count() > 0 && st.develop.learned.contains_key(key)
        });
    });
    let map = ViewMap::of(st, app);
    let chosen = usize::try_from(app.get_component()).ok();
    let aspect = st.develop.source_size.1 as f32 / st.develop.source_size.0.max(1) as f32;
    let mut loose = 0;
    let pins: Vec<MaskPin> = a
        .mask
        .components
        .iter()
        .enumerate()
        .map(|(c, part)| {
            let (u, v) = place_of(st, a.id, c, &part.shape).unwrap_or_else(|| {
                let (row, col) = (loose / LOOSE_PER_ROW, loose % LOOSE_PER_ROW);
                loose += 1;
                (
                    LOOSE_STEP * (col + 1) as f32,
                    LOOSE_STEP * aspect.max(0.1) * (row + 1) as f32,
                )
            });
            let (x, y) = map.to_view(u, v);
            MaskPin {
                index: i32::try_from(c).unwrap_or(i32::MAX),
                x,
                y,
                icon: icon_of(&part.shape),
                label: crate::i18n::text(part.shape.name()).into(),
                chosen: Some(c) == chosen,
            }
        })
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .collect();
    crate::panel::startup::sync_rows(&model, pins);
}

/// How many learned shapes' centroids are cached.
#[cfg(test)]
pub(super) fn cached() -> usize {
    MIDDLES.with(|m| m.borrow().len())
}
