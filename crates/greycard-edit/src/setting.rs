//! Which settings a change to an edit moved, and an edit with some of
//! them put back: what tells one step of the history from the next
//! (a step is one setting, or one act on several), and what Compress
//! history rebuilds its states from ([`crate::Line::compress_history`]).
//!
//! A setting is named by where it sits in the edit as JSON, by its
//! keys, as the sparse writer's rules are ([`crate::sparse`]): the
//! Exposure is `light/exposure`, a mask's Exposure
//! `adjustments/#7/look/light/exposure`. So a field added to the edit
//! is a setting of its own with nothing to list. Where the path stops:
//!
//! - At a value that is no object or list: a number, a switch, a name.
//! - At an object whose keys differ between the two edits, or whose
//!   `kind` or `mode` does (a tagged enum's variant, a field left out
//!   at its default): the object is one setting, since its fields mean
//!   nothing apart.
//! - At a list, unless both are lists of the same items by `id` (the
//!   masks, the repair patches), which are looked into item by item. A
//!   list of those whose ids differ (an item added, removed or moved)
//!   is a *structural* setting: the other settings' paths go through
//!   it, so nothing is moved across it.
//! - At [`WHOLE`]'s sections, each one setting: a turn, a straighten or
//!   a perspective refits the crop, and a profile its tone curve.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::Edit;

/// The sections that are one setting whatever moved in them, by key.
pub const WHOLE: [&str; 2] = ["geometry", "camera"];

/// One step of a setting's path: an object's key, or an item of a list
/// by its id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Seg {
    Key(String),
    Id(String),
}

/// A setting of an edit, by its path ([`moved`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Setting {
    path: Vec<Seg>,
    /// A list of items by id whose ids differ: see the module's notes.
    structural: bool,
}

impl Setting {
    /// Whether the setting is a list of items by id whose ids moved.
    pub fn structural(&self) -> bool {
        self.structural
    }

    /// Whether `self` holds `other`: the same path, or one `other`'s
    /// goes on from.
    pub fn holds(&self, other: &Setting) -> bool {
        other.path.starts_with(&self.path)
    }

    /// Whether `self` and `other` are one part of the edit, or one holds
    /// the other: a white balance's mode moved, then its temperature.
    pub fn meets(&self, other: &Setting) -> bool {
        self.holds(other) || other.holds(self)
    }

    /// The path written out, `/` between its steps and `#` before an
    /// id: for the log and the tests.
    pub fn path(&self) -> String {
        self.path
            .iter()
            .map(|s| match s {
                Seg::Key(k) => k.clone(),
                Seg::Id(id) => format!("#{id}"),
            })
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// The settings that differ between `a` and `b`, each once, in path
/// order; none when they are the same as states are (the process, the
/// schema's version, and where the state was placed are no settings).
///
/// Compared section by section first, so a slider's move costs the
/// one section's JSON and no more: this runs at every move of a
/// control on the panel.
pub fn moved(a: &Edit, b: &Edit) -> Vec<Setting> {
    // Every field named, so a field added to the edit is a compile
    // error here until it is one of these.
    let Edit {
        version: _,
        process: _,
        frame_pending: _,
        light,
        display_curve,
        white_balance,
        noise,
        detail,
        sharpen,
        output_sharpen,
        curves,
        mixer,
        color,
        bw,
        negative,
        grading,
        tint,
        look_lut,
        lens,
        geometry,
        vignette,
        grain,
        effects,
        lens_blur,
        film,
        demosaic,
        hot_pixels,
        highlight_fill,
        camera,
        adjustments,
        retouch,
        lift,
        own_render,
        own_tone_curve,
        placed_under: _,
        unturned: _,
    } = a;
    let mut out = BTreeSet::new();
    let mut field = |key: &str, moved: bool, va: &dyn Fn() -> Value, vb: &dyn Fn() -> Value| {
        if !moved {
            return;
        }
        let path = vec![Seg::Key(key.to_string())];
        if WHOLE.contains(&key) {
            out.insert(Setting {
                path,
                structural: false,
            });
        } else {
            diff(&va(), &vb(), path, &mut out);
        }
    };
    macro_rules! section {
        ($f:ident, $key:literal) => {
            field($key, *$f != b.$f, &|| value($f), &|| value(&b.$f))
        };
    }
    section!(light, "light");
    section!(display_curve, "display_curve");
    section!(white_balance, "white_balance");
    section!(noise, "noise");
    section!(detail, "detail");
    section!(sharpen, "sharpen");
    section!(output_sharpen, "output_sharpen");
    section!(curves, "curves");
    section!(mixer, "mixer");
    section!(color, "color");
    section!(bw, "bw");
    section!(negative, "negative");
    section!(grading, "grading");
    section!(tint, "tint");
    section!(look_lut, "look");
    section!(lens, "lens");
    section!(geometry, "geometry");
    section!(vignette, "vignette");
    section!(grain, "grain");
    section!(effects, "effects");
    section!(lens_blur, "lens_blur");
    section!(film, "film");
    section!(demosaic, "demosaic");
    section!(hot_pixels, "hot_pixels");
    section!(highlight_fill, "highlight_fill");
    section!(camera, "camera");
    section!(retouch, "retouch");
    section!(lift, "lift");
    section!(own_render, "own_render");
    section!(own_tone_curve, "own_tone_curve");
    // The masks a mask at a time, so a slider on one costs that one's
    // JSON, and not every mask's; and that without its shapes
    // ([`adjustment`]).
    if *adjustments != b.adjustments {
        let key = Seg::Key("adjustments".to_string());
        let ids = |l: &[crate::Adjustment]| l.iter().map(|a| a.id).collect::<Vec<_>>();
        if ids(adjustments) == ids(&b.adjustments) {
            for (x, y) in adjustments.iter().zip(&b.adjustments) {
                if x != y {
                    let path = vec![key.clone(), Seg::Id(x.id.to_string())];
                    adjustment(x, y, path, &mut out);
                }
            }
        } else {
            out.insert(Setting {
                path: vec![key],
                structural: true,
            });
        }
    }
    out.into_iter().collect()
}

/// The settings that differ between masks `x` and `y`, the same ids,
/// at `path`, into `out`: as [`diff`] finds them in their JSON, but with
/// the mask's shapes left out of it, the same empty list on both sides,
/// and compared as they are. The shapes are what makes a mask heavy (a
/// brush's strokes, thousands of points), and a slider on the mask
/// moves none of them: made into JSON at every move, they cost a
/// painted mask tens of milliseconds a move.
///
/// Shapes that differ are one setting, `mask/components`, as [`diff`]
/// would find them: a shape carries no id, so their list is never
/// looked into. Unless what moved with them is already one setting
/// that holds them (the mask whose keys differ, or the adjustment).
fn adjustment(
    x: &crate::Adjustment,
    y: &crate::Adjustment,
    path: Vec<Seg>,
    out: &mut BTreeSet<Setting>,
) {
    // Every field named, so a field added to either is a compile error
    // here until it is in the JSON or compared beside it.
    let bare = |a: &crate::Adjustment| crate::Adjustment {
        id: a.id,
        name: a.name.clone(),
        enabled: a.enabled,
        mask: crate::mask::Mask {
            components: Vec::new(),
            invert: a.mask.invert,
            refine: a.mask.refine,
            shift: a.mask.shift,
            levels: a.mask.levels,
            gaps: a.mask.gaps,
        },
        look: a.look.clone(),
        opacity: a.opacity,
    };
    diff(&value(&bare(x)), &value(&bare(y)), path.clone(), out);
    if x.mask.components != y.mask.components {
        let mut path = path;
        path.extend(["mask", "components"].map(|k| Seg::Key(k.to_string())));
        let shapes = Setting {
            path,
            structural: false,
        };
        if !out.iter().any(|s| s.holds(&shapes)) {
            out.insert(shapes);
        }
    }
}

/// `settings` with any one another of them holds left out, so each
/// part of the edit is in one of them: a mask's opacity left out at
/// its default makes the mask one setting, which holds its Exposure.
pub fn outermost(settings: impl IntoIterator<Item = Setting>) -> Vec<Setting> {
    let all: BTreeSet<Setting> = settings.into_iter().collect();
    all.iter()
        .filter(|s| !all.iter().any(|o| o != *s && o.holds(s)))
        .cloned()
        .collect()
}

/// `edit` with `settings` as `base` has them: each path's value taken
/// from `base`'s, or left out where `base` has none. Everything else is
/// `edit`'s, the process and the schema's version with it. None when a
/// path does not reach into `edit`, or the result does not read as an
/// edit; neither happens to settings [`moved`] found between two
/// states with the same masks and patches.
pub fn put_back(edit: &Edit, settings: &[Setting], base: &Edit) -> Option<Edit> {
    if settings.is_empty() {
        return Some(edit.clone());
    }
    let mut out = value(edit);
    let from = value(base);
    for s in settings {
        let (last, parents) = s.path.split_last()?;
        let target = walk_mut(&mut out, parents)?;
        let source = walk(&from, parents).and_then(|v| step(v, last));
        set(target, last, source.cloned())?;
    }
    let mut put: Edit = serde_json::from_value(out).ok()?;
    // Not written, so not in the JSON: the edit's own.
    put.unturned = edit.unturned;
    Some(put)
}

/// `t` as JSON, its numbers as the file writes them.
fn value<T: Serialize>(t: &T) -> Value {
    crate::sparse::full_value(t)
}

/// The settings that differ between `a` and `b`, at `path`, into `out`.
fn diff(a: &Value, b: &Value, path: Vec<Seg>, out: &mut BTreeSet<Setting>) {
    if a == b {
        return;
    }
    let leaf = |structural| Setting {
        path: path.clone(),
        structural,
    };
    match (a, b) {
        (Value::Object(x), Value::Object(y)) if same_shape(x, y) => {
            for (k, v) in x {
                let mut p = path.clone();
                p.push(Seg::Key(k.clone()));
                diff(v, &y[k], p, out);
            }
        }
        (Value::Array(x), Value::Array(y)) => match (ids(x), ids(y)) {
            (Some(ix), Some(iy)) if ix == iy => {
                for ((id, v), w) in ix.into_iter().zip(x).zip(y) {
                    let mut p = path.clone();
                    p.push(Seg::Id(id));
                    diff(v, w, p, out);
                }
            }
            (Some(_), Some(_)) => {
                out.insert(leaf(true));
            }
            _ => {
                out.insert(leaf(false));
            }
        },
        _ => {
            out.insert(leaf(false));
        }
    }
}

/// Whether two objects are the same kind of thing, to be looked into
/// key by key: the same keys, and the same tag where they carry one.
fn same_shape(x: &Map<String, Value>, y: &Map<String, Value>) -> bool {
    x.len() == y.len()
        && x.keys().all(|k| y.contains_key(k))
        && ["kind", "mode"].iter().all(|t| x.get(*t) == y.get(*t))
}

/// The ids of a list's items, when every item is an object with one,
/// each once: a list to look into item by item. An empty list is one.
fn ids(list: &[Value]) -> Option<Vec<String>> {
    let ids: Vec<String> = list
        .iter()
        .map(|v| match v.get("id")? {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let unique: BTreeSet<&String> = ids.iter().collect();
    (unique.len() == ids.len()).then_some(ids)
}

/// The value one step of a path down from `v`.
fn step<'a>(v: &'a Value, seg: &Seg) -> Option<&'a Value> {
    match seg {
        Seg::Key(k) => v.as_object()?.get(k),
        Seg::Id(id) => v.as_array()?.iter().find(|i| is_item(i, id)),
    }
}

fn is_item(item: &Value, id: &str) -> bool {
    match item.get("id") {
        Some(Value::Number(n)) => n.to_string() == id,
        Some(Value::String(s)) => s == id,
        _ => false,
    }
}

fn walk<'a>(mut v: &'a Value, path: &[Seg]) -> Option<&'a Value> {
    for seg in path {
        v = step(v, seg)?;
    }
    Some(v)
}

fn walk_mut<'a>(mut v: &'a mut Value, path: &[Seg]) -> Option<&'a mut Value> {
    for seg in path {
        v = match seg {
            Seg::Key(k) => v.as_object_mut()?.get_mut(k)?,
            Seg::Id(id) => v.as_array_mut()?.iter_mut().find(|i| is_item(i, id))?,
        };
    }
    Some(v)
}

/// The last step of a path set to `to` in `parent`, or taken out for
/// none. An item of a list is never taken out: one a path names is in
/// both edits.
fn set(parent: &mut Value, seg: &Seg, to: Option<Value>) -> Option<()> {
    match seg {
        Seg::Key(k) => {
            let object = parent.as_object_mut()?;
            match to {
                Some(v) => object.insert(k.clone(), v),
                None => object.remove(k),
            };
        }
        Seg::Id(id) => {
            let item = parent.as_array_mut()?.iter_mut().find(|i| is_item(i, id))?;
            *item = to?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests;
