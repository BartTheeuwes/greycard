use serde_json::Value;

use super::*;
use crate::mask::{Component, Mask, Shape};
use crate::retouch::{Method, Patch};
use crate::testing::exposed;
use crate::{Adjustment, Look, WhiteBalance};

fn paths(a: &Edit, b: &Edit) -> Vec<String> {
    moved(a, b).iter().map(Setting::path).collect()
}

/// An edit with a mask, a repair patch, a crop, a custom white balance
/// and the fields left out at their defaults set: every kind of thing a
/// path goes through.
fn populated() -> Edit {
    let mut e = exposed(0.5);
    e.white_balance = WhiteBalance::Custom {
        temperature: 5200.0,
        tint: 0.002,
    };
    e.geometry.crop = Some(crate::geometry::Crop {
        x: 0.1,
        y: 0.1,
        w: 0.5,
        h: 0.5,
    });
    e.highlight_fill = Some("hl-1".into());
    e.lift = Some(1.0);
    e.vignette.center = [0.4, 0.6];
    e.vignette.place = crate::vignette::Place::Display;
    e.grain.roughness = 0.8;
    e.film.set_halation(1.5);
    e.film.set_grain(0.5);
    e.film.set_grain_color(Some(0.25));
    e.film.format = crate::FilmFormat::FourFive;
    let mut look = Look::default();
    look.light.exposure = -1.0;
    e.adjustments.push(Adjustment {
        id: 7,
        name: "Linear 1".into(),
        mask: Mask {
            components: vec![Component {
                shape: Shape::Linear {
                    from: [0.0, 0.0],
                    to: [1.0, 1.0],
                    curvature: 0.0,
                },
                ..Default::default()
            }],
            ..Default::default()
        },
        look,
        opacity: 0.8,
        ..Default::default()
    });
    e.retouch.patches.push(Patch {
        id: 3,
        method: Method::Heal,
        points: vec![[0.5, 0.5]],
        radius: 0.02,
        feather: 0.5,
        opacity: 1.0,
        ..Default::default()
    });
    e
}

#[test]
fn one_slider_is_one_setting_and_two_are_two() {
    let a = exposed(0.0);
    let mut b = exposed(0.5);
    assert_eq!(paths(&a, &b), ["light/exposure"]);
    b.light.tone.contrast = 0.2;
    assert_eq!(paths(&a, &b), ["light/exposure", "light/tone/contrast"]);
    assert!(paths(&a, &a).is_empty());
}

#[test]
fn the_process_and_the_placing_are_no_settings() {
    let a = exposed(0.5);
    let mut b = a.clone();
    b.process += 1;
    b.version += 1;
    b.placed_under = 1;
    assert!(moved(&a, &b).is_empty());
}

#[test]
fn a_mask_is_looked_into_by_its_id_and_one_added_is_structural() {
    let a = populated();
    let mut b = a.clone();
    b.adjustments[0].look.light.exposure = -0.5;
    assert_eq!(paths(&a, &b), ["adjustments/#7/look/light/exposure"]);
    assert!(!moved(&a, &b)[0].structural());

    let mut c = a.clone();
    c.adjustments.push(Adjustment {
        id: 8,
        ..Default::default()
    });
    let m = moved(&a, &c);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].path(), "adjustments");
    assert!(m[0].structural());

    let mut d = a.clone();
    d.retouch.patches[0].radius = 0.05;
    assert_eq!(paths(&a, &d), ["retouch/patches/#3/radius"]);
    d.retouch.patches.clear();
    assert!(moved(&a, &d)[0].structural());
}

#[test]
fn a_quick_brush_is_a_setting_and_its_next_stroke_is_not() {
    let mut a = populated();
    a.adjustments[0].quick_brush = Some(crate::brush::QuickBrush {
        id: "midtones-minus".into(),
        radius: 0.1,
        ..Default::default()
    });
    let mut b = a.clone();
    b.adjustments[0].quick_brush.as_mut().unwrap().radius = 0.2;
    assert!(moved(&a, &b).is_empty());
    b.adjustments[0].opacity = 0.5;
    assert_eq!(paths(&a, &b), ["adjustments/#7/opacity"]);
    b.adjustments[0].quick_brush.as_mut().unwrap().id = "another".into();
    assert_eq!(
        paths(&a, &b),
        ["adjustments/#7/masking_brush/id", "adjustments/#7/opacity"]
    );
}

/// A field left out at its default, moved off it or back, is a setting
/// of its own like the fields written beside it: how a field is
/// written decides nothing of what one setting is. So a section's
/// other controls stay apart from it, in a step and in a compress.
#[test]
fn a_field_left_out_at_its_default_is_a_setting_of_its_own() {
    let a = populated();
    let mut b = a.clone();
    // The opacity is left out at whole.
    b.adjustments[0].opacity = 1.0;
    assert_eq!(paths(&a, &b), ["adjustments/#7/opacity"]);
    assert_eq!(paths(&b, &a), ["adjustments/#7/opacity"]);
    b.adjustments[0].look.light.exposure = 0.3;
    assert_eq!(
        paths(&a, &b),
        [
            "adjustments/#7/look/light/exposure",
            "adjustments/#7/opacity"
        ]
    );
    let base = Edit::default();
    type Change = fn(&mut Edit);
    let left_out: [(Change, &str); 8] = [
        (|e| e.vignette.center = [0.4, 0.5], "vignette/center"),
        (
            |e| e.vignette.place = crate::vignette::Place::Display,
            "vignette/place",
        ),
        (|e| e.grain.roughness = 0.8, "grain/roughness"),
        (|e| e.film.set_halation(1.5), "film/halation_amount"),
        (|e| e.film.set_grain(0.5), "film/grain_amount"),
        (
            |e| e.film.set_grain_color(Some(0.5)),
            "film/grain_color_amount",
        ),
        (
            |e| e.film.format = crate::FilmFormat::SixSeven,
            "film/format",
        ),
        (|e| e.lift = Some(1.0), "lift"),
    ];
    for (change, path) in left_out {
        let mut b = base.clone();
        change(&mut b);
        assert_eq!(paths(&base, &b), [path]);
        assert_eq!(paths(&b, &base), [path]);
        // Beside another control of its section, two settings, and
        // neither holds the other.
        b.vignette.feather = 0.75;
        b.grain.size = 1.5;
        b.film.paper = "paper".into();
        let found = moved(&base, &b);
        assert!(found.iter().any(|s| s.path() == path), "{path}: {found:?}");
        assert_eq!(outermost(found.clone()), found, "{path}");
    }
}

/// The grain's Type is named `kind`, as a tagged enum's tag is, but it
/// is a field: the grain's other controls are not in its setting.
#[test]
fn a_field_named_as_a_tag_is_a_setting_of_its_own() {
    let base = Edit::default();
    let mut b = base.clone();
    b.grain.kind = crate::grain::Kind::Tabular;
    assert_eq!(paths(&base, &b), ["grain/kind"]);
    b.grain.amount = 0.5;
    assert_eq!(paths(&base, &b), ["grain/amount", "grain/kind"]);
}

#[test]
fn the_geometry_and_a_white_balances_mode_are_one_setting_each() {
    let a = populated();
    let mut b = a.clone();
    b.geometry.angle = 2.0;
    if let Some(crop) = &mut b.geometry.crop {
        crop.w = 0.4;
    }
    assert_eq!(paths(&a, &b), ["geometry"]);

    let mut c = a.clone();
    c.white_balance = WhiteBalance::Custom {
        temperature: 5200.0,
        tint: 0.004,
    };
    let tint = paths(&a, &c);
    assert_eq!(tint.len(), 1);
    assert!(tint[0].starts_with("white_balance/"), "{tint:?}");
    c.white_balance = WhiteBalance::AsShot;
    assert_eq!(paths(&a, &c), ["white_balance"]);
}

#[test]
fn put_back_takes_the_settings_from_the_base_and_the_rest_from_the_edit() {
    let a = populated();
    let mut b = a.clone();
    b.light.exposure = 1.5;
    b.vignette.amount = -0.5;
    b.adjustments[0].look.light.exposure = 0.25;
    b.process = a.process + 1;
    let exposure: Vec<Setting> = moved(&a, &b)
        .into_iter()
        .filter(|s| s.path() == "light/exposure")
        .collect();
    let put = put_back(&b, &exposure, &a).unwrap();
    assert_eq!(put.light.exposure, a.light.exposure);
    assert_eq!(put.vignette.amount, -0.5);
    assert_eq!(put.adjustments[0].look.light.exposure, 0.25);
    assert_eq!(put.process, b.process, "the edit's, not the base's");
    let all = put_back(&b, &moved(&a, &b), &a).unwrap();
    assert!(moved(&all, &a).is_empty());
}

/// Every leaf of a populated edit moved in turn: each move is a setting
/// [`moved`] finds, the same either way, and one whose path leads to
/// the leaf or holds it, but never an object round it outside
/// [`WHOLE`]; and [`put_back`] of what it found makes either edit of the
/// other, exactly. So no field is outside every setting, none takes
/// the fields beside it into its setting, and no path reads or writes
/// the wrong place.
#[test]
fn every_leaf_moved_is_found_and_put_back_exactly() {
    let base = populated();
    let tree = crate::sparse::full_value(&base);
    let mut leaves = Vec::new();
    collect_leaves(&tree, String::new(), &mut leaves);
    let mut checked = 0;
    for pointer in leaves {
        if ["/version", "/process"].contains(&pointer.as_str()) {
            continue;
        }
        // The leaf moved, and the leaf taken out of its object: read
        // back at its default, which a field left out at its default
        // is not written at either.
        let mut changes = Vec::new();
        let mut changed = tree.clone();
        let leaf = changed.pointer_mut(&pointer).unwrap();
        let to = match leaf {
            Value::Bool(b) => Some(Value::Bool(!*b)),
            Value::Number(n) if n.is_u64() => Some(Value::from(n.as_u64().unwrap() + 1)),
            Value::Number(n) if n.is_i64() => Some(Value::from(n.as_i64().unwrap() + 1)),
            Value::Number(n) => Some(Value::from(n.as_f64().unwrap() + 0.25)),
            _ => None,
        };
        if let Some(to) = to {
            *leaf = to;
            changes.push(changed);
        }
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let mut taken = tree.clone();
        if let Some(Value::Object(o)) = taken.pointer_mut(parent) {
            o.remove(key);
            changes.push(taken);
        }
        for changed in changes {
            let Ok(other) = serde_json::from_value::<Edit>(changed) else {
                continue;
            };
            if other == base {
                continue;
            }
            let found = moved(&base, &other);
            assert!(!found.is_empty(), "{pointer}: nothing found");
            assert_eq!(found, moved(&other, &base), "{pointer}: either way");
            assert!(
                found.iter().any(|s| leads_to(&s.path(), &pointer)),
                "{pointer}: found {:?}",
                found.iter().map(Setting::path).collect::<Vec<_>>()
            );
            // Found at the leaf, or at the list without ids it is in, and
            // never as an object round it, but for a variant changed (a
            // tag taken out, read back as another) and the sections that
            // are one setting whole.
            let other_tree = crate::sparse::full_value(&other);
            for s in &found {
                if s.path
                    .first()
                    .is_some_and(|k| *k == Seg::Key(WHOLE[0].into()))
                    || s.path
                        .first()
                        .is_some_and(|k| *k == Seg::Key(WHOLE[1].into()))
                {
                    continue;
                }
                if let (Some(Value::Object(x)), Some(Value::Object(y))) =
                    (walk(&tree, &s.path), walk(&other_tree, &s.path))
                    && variant_moved(x, y)
                {
                    continue;
                }
                for t in [&tree, &other_tree] {
                    assert!(
                        !walk(t, &s.path).is_some_and(Value::is_object),
                        "{pointer}: found as the object {}",
                        s.path()
                    );
                }
            }
            assert_eq!(
                put_back(&other, &found, &base).as_ref(),
                Some(&base),
                "{pointer}: put back onto the moved edit"
            );
            assert_eq!(
                put_back(&base, &found, &other).as_ref(),
                Some(&other),
                "{pointer}: put back onto the base"
            );
            checked += 1;
        }
    }
    assert!(checked > 200, "only {checked} moves checked");
}

fn collect_leaves(v: &Value, pointer: String, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            for (k, v) in o {
                collect_leaves(v, format!("{pointer}/{k}"), out);
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                collect_leaves(v, format!("{pointer}/{i}"), out);
            }
        }
        _ => out.push(pointer),
    }
}

/// Whether a setting's path names the JSON pointer's leaf or an object
/// or list holding it: each step a key of the pointer's, or an item's
/// id where the pointer has its index.
fn leads_to(path: &str, pointer: &str) -> bool {
    let keys: Vec<&str> = pointer.trim_start_matches('/').split('/').collect();
    let steps: Vec<&str> = path.split('/').collect();
    steps.len() <= keys.len()
        && steps
            .iter()
            .zip(&keys)
            .all(|(s, k)| s == k || (s.starts_with('#') && k.parse::<usize>().is_ok()))
}

/// A mask's shapes, compared as they are and kept out of its JSON
/// ([`adjustment`]), give the settings the whole mask's JSON gives: a
/// shape moved, added, taken out or all of them gone, alone and with a
/// slider, the mask's switch, its Refine edge or its opacity (each
/// left out at its default, a key on one side only).
#[test]
fn a_masks_shapes_kept_out_of_its_json_are_found_as_in_it() {
    let a = populated();
    let by_json = |x: &Edit, y: &Edit| {
        let mut out = BTreeSet::new();
        for (p, q) in x.adjustments.iter().zip(&y.adjustments) {
            let path = vec![Seg::Key("adjustments".into()), Seg::Id(p.id.to_string())];
            diff(&value(p), &value(q), path, &mut out);
        }
        out.into_iter().map(|s| s.path()).collect::<Vec<_>>()
    };
    let brush = Component {
        shape: Shape::Brush {
            strokes: vec![crate::brush::Stroke {
                points: vec![[0.2, 0.2], [0.3, 0.3]],
                radius: 0.02,
                feather: 0.5,
                flow: 1.0,
                op: Default::default(),
            }],
        },
        ..Default::default()
    };
    type Change = Box<dyn Fn(&mut crate::Adjustment)>;
    let shapes: [Change; 5] = [
        Box::new(|_| {}),
        Box::new(|m| {
            if let Shape::Linear { to, .. } = &mut m.mask.components[0].shape {
                to[0] = 0.5;
            }
        }),
        Box::new(move |m| m.mask.components.push(brush.clone())),
        Box::new(|m| m.mask.components[0].invert = true),
        Box::new(|m| m.mask.components.clear()),
    ];
    let others: [Change; 6] = [
        Box::new(|_| {}),
        Box::new(|m| m.look.light.exposure = 0.3),
        Box::new(|m| m.mask.invert = true),
        Box::new(|m| m.mask.refine = 0.4),
        Box::new(|m| m.opacity = 1.0),
        Box::new(|m| m.name = "Painted".into()),
    ];
    let mut checked = 0;
    for shape in &shapes {
        for other in &others {
            let mut b = a.clone();
            shape(&mut b.adjustments[0]);
            other(&mut b.adjustments[0]);
            if b == a {
                continue;
            }
            assert_eq!(paths(&a, &b), by_json(&a, &b));
            assert_eq!(paths(&b, &a), by_json(&b, &a));
            checked += 1;
        }
    }
    assert_eq!(checked, 29);
    // A shape moved is the one setting of the shapes.
    let mut b = a.clone();
    b.adjustments[0].mask.components[0].invert = true;
    assert_eq!(paths(&a, &b), ["adjustments/#7/mask/components"]);
}
