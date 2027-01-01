//! The LENS BLUR section's tools on the picture: Pick focus, which sets
//! the Focus to the depth near one click, and Show focus, which paints
//! what lies in the focus range as Show overlay paints a mask. Both read
//! the map the window's develop gave the lens blur
//! (`FillReport::depth_given`), over the develop's own frame, which the
//! view maps a point to through the crop and the straighten.

use std::sync::Arc;

use greycard_edit::Edit;
use greycard_edit::brush::Raster;
use greycard_edit::mask::{Component, Mask, Shape};
use greycard_render::finish::{Baked, Local, RasterRef};

use crate::{App, State, tr};

/// Pick focus's click at `(x, y)` on the view: the Focus set to the
/// median depth near it, off Auto. Whether it was: not before the
/// lens blur has its map, nor off the picture.
pub(crate) fn pick_focus(st: &State, app: &App, x: f32, y: f32) -> bool {
    let Some(depth) = st.develop.lens_depth.as_ref() else {
        return false;
    };
    let (sw, sh) = st.develop.source_size;
    if sw == 0 || sh == 0 {
        return false;
    }
    let (u, v) = crate::panel::viewport::view_to_source(st, app, x, y);
    let at = (u, v * sw as f32 / sh as f32);
    let Some(q) = greycard_engine::lens_blur::focus_near(&depth.map, at) else {
        return false;
    };
    tracing::info!("pick focus at ({:.3}, {:.3}): disparity {q:.3}", at.0, at.1);
    app.set_lens_blur_far((1.0 - q).clamp(0.0, 0.99));
    app.set_lens_blur_auto(false);
    true
}

/// What a Pick focus that set nothing says: that the map is being made,
/// while it is; nothing where it will not come or the click was off the
/// picture, which the log says.
pub(crate) fn pick_missed(st: &State) -> Option<String> {
    if st.develop.lens_depth.is_none() && st.develop.lens_depth_pending {
        return Some(tr!("Making the depth map..."));
    }
    tracing::info!(
        "pick focus: nothing set (the map {})",
        if st.develop.lens_depth.is_some() {
            "held; the click off the picture"
        } else {
            "not to come"
        }
    );
    None
}

/// Show focus's overlay for `edit`: a local with no look whose mask is
/// what lies in the focus range, put after `locals`, and its place for
/// the view's `show_mask`. None while Show focus is off, the lens blur
/// does nothing, or its map is not here; nor with the masks' room all
/// taken. Kept by the map, the focus, and the range, so a redraw
/// uploads it once.
pub(crate) fn focus_shown(
    st: &mut State,
    app: &App,
    edit: &Edit,
    locals: &mut Vec<Local>,
) -> Option<usize> {
    if !app.get_show_focus() || locals.len() >= greycard_edit::MAX_MASKS {
        return None;
    }
    let options = edit.lens_blur.options()?;
    let depth = st.develop.lens_depth.as_ref()?;
    // Kept by the focus as set, Auto as itself: the map's key covers
    // where Auto finds it, so the map is read for it only when made.
    let key = (
        depth.key,
        options.focus.map_or(u32::MAX, f32::to_bits),
        options.range.to_bits(),
    );
    let raster = match &st.develop.focus_shown {
        Some((k, r)) if *k == key => r.clone(),
        _ => {
            let q = options
                .focus
                .unwrap_or_else(|| greycard_engine::lens_blur::auto_focus(&depth.map, depth.af));
            let focus = options.focus_at(q);
            let map = &depth.map;
            let aspect = map.height as f32 / map.width.max(1) as f32;
            let r = RasterRef(Arc::new(Raster::from_data(
                aspect,
                map.width,
                greycard_engine::lens_blur::in_focus(map, &focus),
            )));
            st.develop.focus_shown = Some((key, r.clone()));
            r
        }
    };
    locals.push(Local {
        baked: Baked::of(&greycard_edit::Look::default()),
        mask: Mask {
            components: vec![Component {
                shape: Shape::Brush {
                    strokes: Vec::new(),
                },
                ..Component::default()
            }],
            ..Mask::default()
        },
        aspect: raster.0.aspect,
        enabled: true,
        opacity: 0.0,
        rasters: vec![Some(raster)],
        refined: None,
        depth: None,
    });
    Some(locals.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window holding a lens blur's map over a source of 600 by 400
    /// at zoom one: the near left half, the far right half.
    fn picking() -> (App, std::rc::Rc<crate::Shared>) {
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::retouch_state(&app);
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (600, 400);
            st.develop.zoom = 1.0;
            let (w, h) = (24, 16);
            st.develop.lens_depth = Some(greycard_engine::stages::DepthRef {
                key: 3,
                map: Arc::new(greycard_ai::Mask::new(
                    w,
                    h,
                    (0..w * h)
                        .map(|i| if i % w < w / 2 { 0.9 } else { 0.25 })
                        .collect(),
                )),
                af: None,
            });
        }
        (app, state)
    }

    /// Pick focus reads the map where the view shows the point: the
    /// Focus set to the depth there and off Auto; before the map, or
    /// off the picture, nothing is set.
    #[test]
    fn pick_focus_sets_the_focus_to_the_depth_there() {
        let (app, state) = picking();
        app.set_lens_blur_auto(true);
        let at = |u: f32, v: f32| {
            crate::panel::viewport::source_to_view(&state.borrow(), &app, u, v * 400.0 / 600.0)
        };
        let (x, y) = at(0.8, 0.5);
        assert!(pick_focus(&state.borrow(), &app, x, y));
        assert!(!app.get_lens_blur_auto());
        assert!((app.get_lens_blur_far() - 0.75).abs() < 1e-5);
        let (x, y) = at(0.2, 0.5);
        assert!(pick_focus(&state.borrow(), &app, x, y));
        assert!((app.get_lens_blur_far() - 0.1).abs() < 1e-5);
        let (x, y) = at(1.5, 0.5);
        assert!(!pick_focus(&state.borrow(), &app, x, y));
        state.borrow_mut().develop.lens_depth = None;
        let (x, y) = at(0.8, 0.5);
        assert!(!pick_focus(&state.borrow(), &app, x, y));
        assert!(
            (app.get_lens_blur_far() - 0.1).abs() < 1e-5,
            "left as it was"
        );
    }

    /// Show focus puts its overlay after the masks while it is on and
    /// the lens blur acts, kept from redraw to redraw; off, or with the
    /// section off, there is none.
    #[test]
    fn show_focus_puts_its_overlay_after_the_masks() {
        let (app, state) = picking();
        let mut edit = Edit::default();
        edit.lens_blur.enabled = true;
        edit.lens_blur.focus = Some(0.9);
        let mut locals = Vec::new();
        let shown = |locals: &mut Vec<Local>, edit: &Edit| {
            focus_shown(&mut state.borrow_mut(), &app, edit, locals)
        };
        assert_eq!(shown(&mut locals, &edit), None, "off");
        app.set_show_focus(true);
        assert_eq!(shown(&mut locals, &edit), Some(0));
        let first = locals[0].rasters[0].clone().unwrap();
        // The near half in focus, the far half not.
        assert!(locals[0].weight_sampled(0.1, 0.5, None) > 0.99);
        assert!(locals[0].weight_sampled(0.9, 0.5, None) < 0.01);
        assert_eq!(locals[0].opacity, 0.0, "no look of its own");
        assert_eq!(shown(&mut locals, &edit), Some(1));
        assert_eq!(locals[1].rasters[0].clone().unwrap(), first, "kept");
        let mut off = edit.clone();
        off.lens_blur.enabled = false;
        assert_eq!(shown(&mut Vec::new(), &off), None);
    }

    /// Opening another frame lets the last frame's map and Show focus's
    /// overlay go: Pick focus sets nothing from it, and Show focus draws
    /// nothing, until the new frame's develop gives its own.
    #[test]
    fn a_new_frame_lets_the_last_frame_s_map_go() {
        let (app, state) = picking();
        let mut edit = Edit::default();
        edit.lens_blur.enabled = true;
        app.set_show_focus(true);
        assert_eq!(
            focus_shown(&mut state.borrow_mut(), &app, &edit, &mut Vec::new()),
            Some(0)
        );
        let (x, y) =
            crate::panel::viewport::source_to_view(&state.borrow(), &app, 0.8, 0.5 * 400.0 / 600.0);
        state.borrow_mut().develop.lens_depth_pending = true;
        crate::panel::mask::learned_for(&mut state.borrow_mut(), std::path::Path::new("/b.dng"));
        {
            let st = state.borrow();
            assert!(st.develop.lens_depth.is_none() && st.develop.focus_shown.is_none());
            assert!(!st.develop.lens_depth_pending);
        }
        app.set_lens_blur_auto(true);
        assert!(!pick_focus(&state.borrow(), &app, x, y));
        assert!(
            app.get_lens_blur_auto(),
            "nothing written into the new frame"
        );
        assert_eq!(
            focus_shown(&mut state.borrow_mut(), &app, &edit, &mut Vec::new()),
            None
        );
    }

    /// A Pick focus that set nothing says the map is being made only
    /// while it is; with the map held (a click off the picture) or none
    /// to come, it says nothing.
    #[test]
    fn a_missed_pick_says_only_what_is_so() {
        let (_app, state) = picking();
        assert_eq!(pick_missed(&state.borrow()), None, "the map held");
        state.borrow_mut().develop.lens_depth = None;
        assert_eq!(pick_missed(&state.borrow()), None, "none to come");
        state.borrow_mut().develop.lens_depth_pending = true;
        assert_eq!(
            pick_missed(&state.borrow()).as_deref(),
            Some(tr!("Making the depth map...").as_str())
        );
    }

    /// Show focus's overlay under Auto is kept by Auto itself, so a
    /// redraw reads nothing of the map; a focus set is kept by its own.
    #[test]
    fn show_focus_under_auto_is_kept_by_auto() {
        let (app, state) = picking();
        let mut edit = Edit::default();
        edit.lens_blur.enabled = true;
        app.set_show_focus(true);
        let shown = |edit: &Edit| {
            focus_shown(&mut state.borrow_mut(), &app, edit, &mut Vec::new());
            state.borrow().develop.focus_shown.clone().unwrap()
        };
        let (key, first) = shown(&edit);
        assert_eq!(key.1, u32::MAX);
        assert_eq!(shown(&edit), (key, first), "kept");
        edit.lens_blur.focus = Some(0.25);
        assert_eq!(shown(&edit).0.1, 0.25f32.to_bits());
    }

    /// The lens blur without its map says the Depth model is needed only
    /// where it is not in the store: a run that failed with it there is
    /// the log's alone. A map being made is held for Pick focus to say.
    #[test]
    fn the_depth_model_is_said_missing_only_where_it_is() {
        use crate::testing::{folder, land_develop, remove_scratch, state_for, window};
        use crate::worker::{DepthReport, FillReport, LearnedReport};
        let app = window(1);
        let (state, _worker) = state_for(&app, folder(1));
        let words = tr!("Lens blur needs the Depth model");
        {
            let mut st = state.borrow_mut();
            st.develop.edit.lens_blur.enabled = true;
            st.develop.edit.lens_blur.amount = 0.6;
            st.sheets.declined.push(greycard_ai::DEPTH.id);
        }
        let missing = || FillReport {
            depth: DepthReport::Missing("the run failed".into()),
            ..FillReport::default()
        };
        let status = land_develop(&app, &state, LearnedReport::Off, missing());
        assert!(status.contains(&words), "{status}");
        let dir = std::env::temp_dir().join(format!(
            "greycard-ui-lens-blur-store-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = greycard_ai::Store::at(&dir);
        let model = &greycard_ai::DEPTH;
        std::fs::create_dir_all(store.dir(model)).unwrap();
        for f in model.files {
            // Sparse: its size is what the store checks.
            std::fs::File::create(store.path(model, f))
                .unwrap()
                .set_len(f.bytes)
                .unwrap();
        }
        assert!(store.have(model));
        state.borrow_mut().develop.store = Some(store);
        let status = land_develop(&app, &state, LearnedReport::Off, missing());
        assert!(!status.contains(&words), "{status}");
        assert!(!state.borrow().develop.lens_depth_pending);
        land_develop(
            &app,
            &state,
            LearnedReport::Off,
            FillReport {
                depth: DepthReport::Pending,
                ..FillReport::default()
            },
        );
        assert!(state.borrow().develop.lens_depth_pending);
        remove_scratch(state, &dir);
    }
}
