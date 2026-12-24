use super::*;

use crate::Pt;
use crate::testing::{click, window};

/// A row of the Adjustments list, keyed by its place: 0 Global, then
/// each mask in turn.
const MASK_ROW: &str = "AdjustmentsList::mask-item";

/// Where the Adjustments list's row `i` (0 Global) is: none while it
/// is scrolled out of the list, which builds only what is in sight.
fn mask_row(app: &App, i: usize) -> Vec<(slint::LogicalPosition, slint::LogicalSize)> {
    crate::testing::keyed(app, MASK_ROW, i)
        .map(|e| crate::testing::bounds_of(&e))
        .into_iter()
        .collect()
}

/// The middle of the bin of the Adjustments list's row `i`, the
/// chosen one.
fn mask_bin(app: &App, i: usize) -> (f32, f32) {
    let row = crate::testing::keyed(app, MASK_ROW, i).unwrap_or_else(|| panic!("no row {i}"));
    let bin = row
        .query_descendants()
        .match_id("AdjustmentsList::mask-bin")
        .find_first()
        .unwrap_or_else(|| panic!("row {i} has no bin"));
    let (at, size) = crate::testing::bounds_of(&bin);
    (at.x + size.width / 2.0, at.y + size.height / 2.0)
}
use crate::worker::Outcome;
use std::cell::Cell;

use slint::Model;

/// The learned shapes an open carries are those the window would
/// ask for at once, each with the model its step names: a Sky whose
/// model is in the store goes with the open, a Subject whose model
/// would be offered does not (the offer comes after the picture),
/// and neither does a shape switched off.
#[test]
fn an_open_carries_the_shapes_the_window_would_ask_for() {
    let dir = crate::testing::scratch_dir("open-asks");
    let store = greycard_ai::Store::at(&dir);
    for f in greycard_ai::SKY.files {
        let path = store.path(&greycard_ai::SKY, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let shape = |shape: Shape, enabled: bool| Component {
        shape,
        enabled,
        ..Component::default()
    };
    let mut edit = Edit::default();
    edit.adjustments.push(Adjustment {
        id: 4,
        mask: Mask {
            components: vec![
                shape(Shape::Subject {}, true),
                shape(Shape::Sky { picks: Vec::new() }, true),
                shape(Shape::Sky { picks: Vec::new() }, false),
            ],
            ..Default::default()
        },
        ..Adjustment::default()
    });
    {
        let mut st = state.borrow_mut();
        st.develop.store = Some(store.clone());
        // SAM declined: the Sky is the sky model's alone, in the store.
        st.sheets.declined = vec![greycard_ai::SAM.id];
        assert!(matches!(
            step_now(&st, &Shape::Subject {}),
            Some(Step::Offer(..))
        ));
        let asks = asks_at_open(&st, &edit);
        assert_eq!(asks.len(), 1, "the Sky alone");
        assert_eq!(asks[0].0, (4, 1));
        assert_eq!(asks[0].1.id, greycard_ai::SKY.id);
    }
    crate::testing::remove_scratch(state, &dir);
}

/// A look slider moved with the overlay showing turns it off, every
/// time; a shape control (feather, invert, Refine edge, the toggle
/// itself) leaves it as it is. Refine edge reads into the mask and
/// is shown again from it.
#[test]
fn a_look_change_hides_the_overlay_and_a_shape_change_does_not() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    app.set_show_mask(true);
    app.set_mask_feather(0.3);
    app.invoke_view_changed();
    app.set_mask_invert(true);
    app.invoke_view_changed();
    app.set_mask_refine(0.4);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "a shape control leaves the overlay");
    let read = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target).adjustments[0]
            .mask
            .refine
    };
    assert_eq!(read(), 0.4);
    app.invoke_target_changed(0);
    app.invoke_target_changed(1);
    assert_eq!(app.get_mask_refine(), 0.4, "shown again from the edit");
    app.set_picture_width(6000);
    app.set_mask_shift(-20.0 / 6000.0);
    app.set_mask_low(0.1);
    app.set_mask_high(0.7);
    app.set_mask_gaps(10.0 / 6000.0);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "nor do the sliders under it");
    app.invoke_target_changed(0);
    app.invoke_target_changed(1);
    assert_eq!(app.get_mask_shift(), -20.0 / 6000.0);
    assert_eq!((app.get_mask_low(), app.get_mask_high()), (0.1, 0.7));
    assert_eq!(app.get_mask_gaps(), 10.0 / 6000.0);
    app.set_exposure(0.5);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a look slider hides it");
    // Turned on by hand, the next look change hides it again.
    app.set_show_mask(true);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "turning it on is not a look change");
    app.set_exposure(0.8);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "every look change hides it");
    assert!(state.borrow().develop.show_mask_kept.is_none());
}

/// A mask's Opacity: a new mask's is whole; the slider reads into
/// the mask and not its look, leaves the overlay whether the mask has
/// an edit or not, is named in the history, and is shown again from
/// the edit; another mask shows its own.
#[test]
fn a_masks_opacity_reads_into_the_mask_and_leaves_the_overlay() {
    use greycard_edit::history::describe;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let before = edit();
    assert_eq!(before.adjustments[0].opacity, 1.0);
    assert_eq!(app.get_mask_opacity(), 1.0);
    app.set_show_mask(true);
    app.set_mask_opacity(0.7);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "no edit to see: the overlay stays");
    let after = edit();
    assert_eq!(after.adjustments[0].opacity, 0.7);
    assert_eq!(after.adjustments[0].look, before.adjustments[0].look);
    assert_eq!(after.adjustments[1].opacity, 1.0, "the other mask's own");
    let name = app.get_adjustment_name().to_string();
    assert_eq!(describe(&before, &after, &[]), format!("{name}: Opacity"));
    app.invoke_target_changed(2);
    assert_eq!(app.get_mask_opacity(), 1.0, "the second mask's");
    app.invoke_target_changed(1);
    assert_eq!(app.get_mask_opacity(), 0.7, "shown again from the edit");
    // With an edit in the mask the Opacity leaves the overlay too: the
    // red is as strong as the Opacity, so it shows what the slider did
    // (issue 471).
    app.set_exposure(0.5);
    app.invoke_view_changed();
    app.set_show_mask(true);
    app.invoke_view_changed();
    app.set_mask_opacity(0.4);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "an edit too: Opacity leaves it");
}

/// With an edit in the mask and Show mask on, every way of moving the
/// Opacity (a drag, the keys, a typed number, and the double-click's
/// reset) leaves the overlay up, and the mask the frame loop paints
/// carries the new Opacity, which the red is mixed in by; a look
/// slider moved after still takes it down (issue 471).
#[test]
fn moving_a_masks_opacity_leaves_the_overlay_on_and_it_follows() {
    use slint::platform::Key;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    rest();
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_stop_placing();
    crate::testing::settle(&app);
    app.set_exposure(0.5);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a look slider hides it");
    app.set_show_mask(true);
    rest();
    const OPACITY: &str = "AdjustmentsSection::opacity-slider";
    // The Opacity the overlay is drawn at: the shown mask's, baked as
    // the frame loop bakes it.
    let painted = || {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        let target = st.develop.target;
        let edit = read_edit(&app, &st.develop.edit, target);
        let locals = bake_locals(
            &edit,
            &mut st.develop.rasters,
            &mut st.develop.learned,
            1.5,
            None,
        )
        .0;
        shown_mask(&app, target).map(|i| locals[i].opacity)
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let check = |how: &str, want: f32| {
        crate::testing::settle(&app);
        assert!(app.get_show_mask(), "{how}: the overlay stays");
        assert!(
            near(app.get_mask_opacity(), want),
            "{how}: {}",
            app.get_mask_opacity()
        );
        let at = painted().unwrap_or_else(|| panic!("{how}: a mask shown"));
        assert!(near(at, want), "{how}: the overlay at {at}");
        rest();
    };
    assert_eq!(painted(), Some(1.0));

    // A drag from the track's middle to its left end.
    let (x, y) = crate::testing::track_middle(&app, OPACITY);
    let (at, _) = crate::testing::by_id(&app, OPACITY);
    crate::testing::drag(&app, &[(x, y), (x - 10.0, y), (at.x - 20.0, y)]);
    check("a drag", 0.0);
    // The keys, the slider focused by its label.
    let (lx, ly) = crate::testing::slider_label(&app, OPACITY);
    click(&app, lx, ly);
    crate::testing::press(&app, Key::UpArrow);
    let keyed = app.get_mask_opacity();
    assert!(keyed > 0.0, "a key up moved it");
    check("a key", keyed);
    // A typed number.
    let (fat, fsize) = crate::testing::slider_field(&app, OPACITY);
    click(&app, fat.x + fsize.width / 2.0, fat.y + fsize.height / 2.0);
    crate::testing::type_text(&app, "40");
    crate::testing::press(&app, Key::Return);
    check("a typed number", 0.4);
    // A double-click on the label: back to whole.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
    click(&app, lx, ly);
    click(&app, lx, ly);
    check("a double-click", 1.0);

    // A look slider still takes it down.
    app.set_exposure(0.8);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a look slider hides it");
}

/// A mask's Detail: its sliders read into the mask's look and not
/// the picture's, a slider moved hides the overlay, its history
/// row, a round trip through the sidecar's JSON and `show_edit`;
/// and the develop asked for again only when the moved slider asks
/// for a plane the shown develop did not come with.
#[test]
fn a_masks_detail_is_its_own_and_a_look_control() {
    use greycard_edit::history::describe;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components
        .push(greycard_edit::mask::Component::default());
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let before = edit();
    assert_eq!(before.adjustments[0].look.detail, Default::default());
    app.set_show_mask(true);
    app.set_local_texture(-0.5);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a Detail slider is a look control");
    let after = edit();
    assert_eq!(after.adjustments[0].look.detail.texture, -0.5);
    assert_eq!(
        after.detail, before.detail,
        "the picture's Detail untouched"
    );
    let name = app.get_adjustment_name().to_string();
    assert_eq!(
        describe(&before, &after, &[]),
        format!("{name}: Texture -50")
    );
    // No texture plane came with the shown develop: the panel's
    // edit is the one sent to be developed.
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .look
            .detail
            .texture,
        -0.5
    );
    // Moved again while that develop is on its way: no second one.
    app.set_local_texture(-0.6);
    app.invoke_view_changed();
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .look
            .detail
            .texture,
        -0.5
    );
    // That develop fails: the plane is not coming, and the next
    // move asks again.
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Failed {
            generation,
            message: "failed on purpose".into(),
        },
    );
    assert_eq!(state.borrow().develop.planes_asked, Default::default());
    app.set_local_texture(-0.55);
    app.invoke_view_changed();
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .look
            .detail
            .texture,
        -0.55
    );
    assert!(state.borrow().develop.planes_asked.texture);
    // It lands with the plane; a slider moved is the finish's alone.
    {
        let mut st = state.borrow_mut();
        st.develop.planes_wants.texture = true;
        st.develop.planes_asked = Default::default();
    }
    app.set_local_texture(-0.8);
    app.invoke_view_changed();
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .look
            .detail
            .texture,
        -0.55
    );
    assert_eq!(edit().adjustments[0].look.detail.texture, -0.8);
    // Dehaze asks for the haze, which is not there.
    app.set_local_dehaze(0.3);
    app.invoke_view_changed();
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .look
            .detail
            .dehaze,
        0.3
    );
    // Through the sidecar's JSON and back onto the panel.
    let saved = edit();
    let back = greycard_edit::Edit::from_json(&saved.to_json()).unwrap();
    assert_eq!(back, saved);
    app.set_local_texture(0.0);
    app.set_local_dehaze(0.0);
    app.set_local_detail_enabled(false);
    {
        let st = state.borrow();
        show_edit(&st, &back, &app, st.develop.target);
    }
    assert!(app.get_local_detail_enabled());
    assert_eq!(
        (app.get_local_texture(), app.get_local_dehaze()),
        (-0.8, 0.3)
    );
    assert_eq!(
        edit().adjustments[0].look.detail,
        back.adjustments[0].look.detail
    );
    // The switch: off keeps the sliders, and is its own row.
    app.set_local_detail_enabled(false);
    app.invoke_view_changed();
    let off = edit();
    assert_eq!(describe(&back, &off, &[]), format!("{name}: Detail off"));
    assert_eq!(off.adjustments[0].look.detail.texture, -0.8);
}

/// A mask's Sharpen is a look control like its Texture: the
/// overlay hidden, its history row, a develop asked for its delta
/// and none for a move after, and through the sidecar's JSON and
/// back onto the panel; the picture's own sharpen untouched.
#[test]
fn a_masks_sharpen_is_its_own_and_a_look_control() {
    use greycard_edit::history::describe;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components
        .push(greycard_edit::mask::Component::default());
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let before = edit();
    app.set_show_mask(true);
    app.set_local_sharpen(-1.0);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a Detail slider is a look control");
    let after = edit();
    assert_eq!(after.adjustments[0].look.detail.sharpen, -1.0);
    assert_eq!(
        after.sharpen, before.sharpen,
        "the picture's sharpen untouched"
    );
    assert_eq!(after.detail.sharpen, 0.0);
    let name = app.get_adjustment_name().to_string();
    assert_eq!(
        describe(&before, &after, &[]),
        format!("{name}: Sharpen -100")
    );
    // The delta is asked for: the panel's edit went to be developed.
    let sent = || {
        state.borrow().develop.edit.adjustments[0]
            .look
            .detail
            .sharpen
    };
    assert_eq!(sent(), -1.0);
    assert!(state.borrow().develop.planes_asked.sharpen);
    // It lands with the delta; a move after is the finish's alone.
    {
        let mut st = state.borrow_mut();
        st.develop.planes_wants.sharpen = true;
        st.develop.planes_asked = Default::default();
    }
    app.set_local_sharpen(0.4);
    app.invoke_view_changed();
    assert_eq!(sent(), -1.0);
    let saved = edit();
    assert_eq!(saved.adjustments[0].look.detail.sharpen, 0.4);
    let back = greycard_edit::Edit::from_json(&saved.to_json()).unwrap();
    assert_eq!(back, saved);
    app.set_local_sharpen(0.0);
    {
        let st = state.borrow();
        show_edit(&st, &back, &app, st.develop.target);
    }
    assert_eq!(app.get_local_sharpen(), 0.4);
    assert_eq!(
        edit().adjustments[0].look.detail,
        back.adjustments[0].look.detail
    );
}

/// A mask's Grain is a section of its own and a look control: on the
/// Masks tab with a mask chosen it shows its Amount alone, -100 to +100,
/// where the picture's GRAIN has Amount, Size, and kind; moving it hides
/// the overlay, edits the mask's share and nothing of the picture's,
/// asks for no develop (it is the output's alone), names its history
/// row, goes through the sidecar's JSON and back onto the panel, and its
/// switch is a step of its own.
#[test]
fn a_masks_grain_is_its_own_section_and_a_look_control() {
    use greycard_edit::history::describe;
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    // Every section folded but Grain, so it is built in the panel.
    let open_grain = || {
        for (_, _, set) in crate::panel::edit::FOLDS {
            set(&app, true);
        }
        app.set_collapsed_grain(false);
        crate::testing::settle(&app);
    };
    let count = |id: &str| ElementHandle::find_by_element_id(&app, id).count();
    let (picture, local, size) = (
        "GrainSection::amount-slider",
        "GrainSection::local-amount-slider",
        "GrainSection::size-slider",
    );
    // The picture's is the Effects tab's, and not on Develop.
    app.set_panel_tab("Develop".into());
    open_grain();
    assert_eq!((count(picture), count(local), count(size)), (0, 0, 0));
    app.set_panel_tab("Effects".into());
    open_grain();
    assert_eq!((count(picture), count(local), count(size)), (1, 0, 1));
    app.set_panel_tab("Masks".into());
    open_grain();
    assert_eq!(
        (count(picture), count(local), count(size)),
        (0, 0, 0),
        "no mask chosen, no mask's Grain"
    );
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    open_grain();
    assert_eq!(
        (count(picture), count(local), count(size)),
        (0, 1, 0),
        "a mask's Grain has its Amount alone"
    );
    let slider = ElementHandle::find_by_element_id(&app, local)
        .next()
        .unwrap();
    assert_eq!(slider.accessible_value_minimum(), Some(-1.0));
    assert_eq!(slider.accessible_value_maximum(), Some(1.0));
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components
        .push(greycard_edit::mask::Component::default());
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let before = edit();
    app.set_show_mask(true);
    app.set_local_grain_amount(-0.7);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a Grain slider is a look control");
    let after = edit();
    assert_eq!(after.adjustments[0].look.grain.amount, -0.7);
    assert!(after.adjustments[0].look.grain.enabled);
    assert_eq!(after.grain, before.grain, "the picture's grain untouched");
    let name = app.get_adjustment_name().to_string();
    assert_eq!(describe(&before, &after, &[]), format!("{name}: Grain -70"));
    assert_eq!(
        state.borrow().develop.planes_asked,
        Default::default(),
        "no develop for the output's share"
    );
    let back = greycard_edit::Edit::from_json(&after.to_json()).unwrap();
    assert_eq!(back, after);
    app.set_local_grain_amount(0.0);
    {
        let st = state.borrow();
        show_edit(&st, &back, &app, st.develop.target);
    }
    assert_eq!(app.get_local_grain_amount(), -0.7);
    assert_eq!(
        edit().adjustments[0].look.grain,
        back.adjustments[0].look.grain
    );
    // The switch: kept share, its own history row.
    app.set_local_grain_enabled(false);
    let off = edit();
    assert!(!off.adjustments[0].look.grain.enabled);
    assert_eq!(off.adjustments[0].look.grain.amount, -0.7);
    assert_eq!(describe(&after, &off, &[]), format!("{name}: Grain off"));
}

/// The picture's GRAIN: Amount runs to 200%, and Roughness sits beside
/// Size, 0 to 100 and back to 50 (the grain as it was) on a reset; a
/// move goes into the edit, names the Grain's history row as Size's
/// does, goes through the sidecar's JSON and back onto the panel. A
/// mask's Grain has no Roughness of its own.
#[test]
fn the_pictures_grain_has_a_roughness_and_runs_to_200() {
    use greycard_edit::history::describe;
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let open_grain = || {
        for (_, _, set) in crate::panel::edit::FOLDS {
            set(&app, true);
        }
        app.set_collapsed_grain(false);
        crate::testing::settle(&app);
    };
    let (amount, roughness) = (
        "GrainSection::amount-slider",
        "GrainSection::roughness-slider",
    );
    app.set_panel_tab("Effects".into());
    open_grain();
    let slider = |id: &str| ElementHandle::find_by_element_id(&app, id).next().unwrap();
    assert_eq!(slider(amount).accessible_value_maximum(), Some(2.0));
    let r = slider(roughness);
    assert_eq!(
        (r.accessible_value_minimum(), r.accessible_value_maximum()),
        (Some(0.0), Some(1.0))
    );
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let before = edit();
    assert_eq!(before.grain.roughness, greycard_edit::grain::ROUGHNESS);
    // A drag that stops on the pixel shown as 50 is the default exactly.
    for near in [0.4958f32, 0.5042] {
        app.set_grain_roughness(near);
        assert_eq!(edit().grain.roughness, greycard_edit::grain::ROUGHNESS);
    }
    // A drag along the slider stores whole steps.
    {
        let (at, size) = crate::testing::by_id(&app, roughness);
        let (left, right) = (at.x + 68.0, at.x + size.width - 60.0);
        let x = left + 0.5 * (right - left);
        let y = at.y + size.height / 2.0;
        crate::testing::drag(&app, &[(x, y), (x + 10.0, y), (x + 37.0, y)]);
        crate::testing::settle(&app);
        let dragged = edit().grain.roughness;
        assert_ne!(
            dragged,
            greycard_edit::grain::ROUGHNESS,
            "the drag moved it"
        );
        assert_eq!((dragged * 100.0).round() / 100.0, dragged, "{dragged}");
    }
    // A double-click puts it back to the default, the grain as it was.
    app.set_grain_roughness(0.9);
    crate::testing::settle(&app);
    let (at, size) = crate::testing::by_id(&app, roughness);
    let (x, y) = (at.x + 30.0, at.y + size.height / 2.0);
    crate::testing::click(&app, x, y);
    crate::testing::click(&app, x, y);
    crate::testing::settle(&app);
    assert_eq!(app.get_grain_roughness(), greycard_edit::grain::ROUGHNESS);
    assert_eq!(edit().grain.roughness, greycard_edit::grain::ROUGHNESS);
    app.set_grain_roughness(0.8);
    app.set_grain_amount(1.6);
    app.invoke_view_changed();
    let after = edit();
    assert_eq!((after.grain.roughness, after.grain.amount), (0.8, 1.6));
    assert_eq!(describe(&before, &after, &[]), "Grain");
    let back = greycard_edit::Edit::from_json(&after.to_json()).unwrap();
    assert_eq!(back, after);
    app.set_grain_roughness(0.5);
    {
        let st = state.borrow();
        show_edit(&st, &back, &app, st.develop.target);
    }
    assert_eq!(app.get_grain_roughness(), 0.8);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    open_grain();
    assert_eq!(
        ElementHandle::find_by_element_id(&app, roughness).count(),
        0,
        "a mask's Grain has no Roughness"
    );
}

/// A Roughness between the slider's steps (a hand-written preset's or
/// file's 0.123) is kept by opening and leaving the frame: no step is
/// recorded, on a developed frame or on one nobody developed, and the
/// value stays as it was written.
#[test]
fn a_roughness_between_steps_survives_opening_and_leaving() {
    use crate::panel::browser::open_row;
    let app = window(3);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let mut between = greycard_edit::Edit::default();
    between.grain.amount = 0.4;
    between.grain.roughness = 0.123;
    {
        let mut st = state.borrow_mut();
        st.sidecars[0].record(between.clone());
        st.sidecars[1] = greycard_edit::Sidecar::starting_at(&between);
    }
    let before = {
        let st = state.borrow();
        (st.sidecars[0].history.len(), st.sidecars[1].recorded())
    };
    assert!(!before.1);
    for row in [0, 1, 2, 0, 2] {
        open_row(&mut state.borrow_mut(), &app, &worker, row, false);
        crate::testing::settle(&app);
    }
    let st = state.borrow();
    assert_eq!(
        (st.sidecars[0].history.len(), st.sidecars[1].recorded()),
        before,
        "nothing recorded"
    );
    assert_eq!(st.sidecars[0].current().grain.roughness, 0.123);
    assert_eq!(st.sidecars[1].current().grain.roughness, 0.123);
}

/// A mask's Output sharpen is a look control beside its Sharpen: the
/// overlay hidden, its history row, no develop asked (it is the
/// finish's alone), through the sidecar's JSON and back onto the panel,
/// and the picture's own output sharpen untouched. Its slider is on a
/// mask's Detail and not on the picture's.
#[test]
fn a_masks_output_sharpen_is_its_own_and_a_look_control() {
    use greycard_edit::history::describe;
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    // Every section folded but Detail, so it is built in the panel.
    let open_detail = || {
        for (_, _, set) in crate::panel::edit::FOLDS {
            set(&app, true);
        }
        app.set_collapsed_detail(false);
        crate::testing::settle(&app);
    };
    let count = |id: &str| ElementHandle::find_by_element_id(&app, id).count();
    let (texture, output) = (
        "DetailSection::texture-slider",
        "DetailSection::output-sharpen-slider",
    );
    app.set_panel_tab("Develop".into());
    open_detail();
    assert_eq!(count(texture), 1, "the picture's Detail is open");
    assert_eq!(count(output), 0, "the picture's Detail has none");
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    open_detail();
    assert_eq!(count(texture), 1, "a mask's Detail is open");
    assert_eq!(count(output), 1, "a mask's Detail has it");
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components
        .push(greycard_edit::mask::Component::default());
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let before = edit();
    app.set_show_mask(true);
    app.set_local_output_sharpen(0.6);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "a Detail slider is a look control");
    let after = edit();
    assert_eq!(after.adjustments[0].look.detail.output_sharpen, 0.6);
    assert_eq!(after.output_sharpen, before.output_sharpen);
    assert_eq!(after.detail.output_sharpen, 0.0);
    let name = app.get_adjustment_name().to_string();
    assert_eq!(
        describe(&before, &after, &[]),
        format!("{name}: Output sharpen +60")
    );
    // The finish's alone: no planes are asked for it.
    assert_eq!(
        state.borrow().develop.planes_asked,
        Default::default(),
        "no develop for a finish's share"
    );
    let back = greycard_edit::Edit::from_json(&after.to_json()).unwrap();
    assert_eq!(back, after);
    app.set_local_output_sharpen(0.0);
    {
        let st = state.borrow();
        show_edit(&st, &back, &app, st.develop.target);
    }
    assert_eq!(app.get_local_output_sharpen(), 0.6);
    assert_eq!(
        edit().adjustments[0].look.detail,
        back.adjustments[0].look.detail
    );
}

/// A mask's Output sharpen has a Radius and a Threshold of its own, on
/// a mask's Detail alone: each shows the picture's, and follows it,
/// until moved; moved, it is the mask's own in the edit and its history
/// row; a double-click gives the picture's back, none in the edit; a
/// take (a share under zero) has them off; the share reaches +200; and
/// an edit with its own shows them back from the sidecar's JSON.
#[test]
fn a_masks_output_sharpen_has_its_own_radius_and_threshold() {
    use greycard_edit::history::describe;
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let open_detail = || {
        for (_, _, set) in crate::panel::edit::FOLDS {
            set(&app, true);
        }
        app.set_collapsed_detail(false);
        crate::testing::settle(&app);
    };
    let count = |id: &str| ElementHandle::find_by_element_id(&app, id).count();
    let (share_id, radius_id, threshold_id) = (
        "DetailSection::output-sharpen-slider",
        "DetailSection::output-radius-slider",
        "DetailSection::output-threshold-slider",
    );
    let enabled = |id: &str| {
        ElementHandle::find_by_element_id(&app, id)
            .find_map(|e| e.accessible_enabled())
            .unwrap_or_else(|| panic!("no slider {id:?}"))
    };
    app.set_panel_tab("Develop".into());
    open_detail();
    assert_eq!(
        count(radius_id) + count(threshold_id),
        0,
        "the picture's has none"
    );
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    open_detail();
    assert_eq!((count(radius_id), count(threshold_id)), (1, 1));
    let top = ElementHandle::find_by_element_id(&app, share_id)
        .find_map(|e| e.accessible_value_maximum());
    assert_eq!(top, Some(2.0), "the share reaches +200");
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components
        .push(greycard_edit::mask::Component::default());
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let detail = || edit().adjustments[0].look.detail;
    // The picture's, and following it, until moved.
    app.set_output_sharpen_radius(2.2);
    app.set_output_sharpen_threshold(0.04);
    crate::testing::settle(&app);
    assert_eq!(app.get_local_output_sharpen_radius(), 2.2);
    assert_eq!(app.get_local_output_sharpen_threshold(), 0.04);
    assert_eq!(
        (
            detail().output_sharpen_radius,
            detail().output_sharpen_threshold
        ),
        (None, None)
    );
    app.set_local_output_sharpen(2.0);
    app.invoke_view_changed();
    assert_eq!(detail().output_sharpen, 2.0);
    // Moved, its own.
    let before = edit();
    let drag = |id: &str| {
        let (at, size) = crate::testing::by_id(&app, id);
        let (left, right) = (at.x + 110.0, at.x + size.width - 60.0);
        let x = left + 0.3 * (right - left);
        let y = at.y + size.height / 2.0;
        crate::testing::drag(&app, &[(x, y), (x + 10.0, y), (x + 60.0, y)]);
        crate::testing::settle(&app);
    };
    drag(radius_id);
    assert!(app.get_local_output_sharpen_radius_own());
    let radius = detail().output_sharpen_radius.expect("its own radius");
    assert_ne!(radius, 2.2);
    assert_eq!(
        app.get_output_sharpen_radius(),
        2.2,
        "the picture's untouched"
    );
    let after = edit();
    let name = app.get_adjustment_name().to_string();
    assert_eq!(
        describe(&before, &after, &[]),
        format!("{name}: Output sharpen")
    );
    // Its own does not follow the picture's.
    app.set_output_sharpen_radius(1.1);
    crate::testing::settle(&app);
    assert_eq!(detail().output_sharpen_radius, Some(radius));
    drag(threshold_id);
    let threshold = detail()
        .output_sharpen_threshold
        .expect("its own threshold");
    assert_ne!(threshold, 0.04);
    // Back from the sidecar's JSON, and onto the panel.
    let back = greycard_edit::Edit::from_json(&edit().to_json()).unwrap();
    assert_eq!(back.adjustments[0].look.detail, detail());
    // A double-click gives the picture's back.
    let click_on = |id: &str| {
        let (at, size) = crate::testing::by_id(&app, id);
        let (x, y) = (at.x + 30.0, at.y + size.height / 2.0);
        click(&app, x, y);
        click(&app, x, y);
        crate::testing::settle(&app);
    };
    click_on(radius_id);
    assert!(!app.get_local_output_sharpen_radius_own());
    assert_eq!(app.get_local_output_sharpen_radius(), 1.1);
    assert_eq!(detail().output_sharpen_radius, None);
    assert_eq!(detail().output_sharpen_threshold, Some(threshold));
    // Shown back from an edit with its own.
    {
        let st = state.borrow();
        show_edit(&st, &back, &app, st.develop.target);
    }
    crate::testing::settle(&app);
    assert!(app.get_local_output_sharpen_radius_own());
    assert_eq!(app.get_local_output_sharpen_radius(), radius);
    assert_eq!(detail(), back.adjustments[0].look.detail);
    // And from one with none: the picture's.
    let mut plain = back.clone();
    plain.adjustments[0].look.detail.output_sharpen_radius = None;
    plain.adjustments[0].look.detail.output_sharpen_threshold = None;
    {
        let st = state.borrow();
        show_edit(&st, &plain, &app, st.develop.target);
    }
    crate::testing::settle(&app);
    assert!(!app.get_local_output_sharpen_threshold_own());
    assert_eq!(
        app.get_local_output_sharpen_threshold(),
        plain.output_sharpen.threshold
    );
    // A take has them off.
    assert!(enabled(radius_id) && enabled(threshold_id));
    app.set_local_output_sharpen(-0.5);
    crate::testing::settle(&app);
    assert!(!enabled(radius_id) && !enabled(threshold_id));
}

/// While the picture's output sharpen does nothing (no Amount, or
/// off), a mask's take has nothing to take from: the share's negative
/// half is out of reach of a drag, a key, and a typed number, and a
/// take already stored stays as it is in the edit through the Amount's
/// going to 0 and back, with no step of its own. With an Amount the
/// whole range is the slider's.
#[test]
fn a_masks_take_is_out_of_reach_while_the_pictures_output_sharpen_does_nothing() {
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use slint::platform::Key;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    rest();
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    for (_, _, set) in crate::panel::edit::FOLDS {
        set(&app, true);
    }
    app.set_collapsed_detail(false);
    crate::testing::settle(&app);
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components
        .push(greycard_edit::mask::Component::default());
    rest();
    const SHARE: &str = "DetailSection::output-sharpen-slider";
    let share = || app.get_local_output_sharpen();
    let lowest = || {
        ElementHandle::find_by_element_id(&app, SHARE)
            .find_map(|e| e.accessible_value_minimum())
            .unwrap()
    };
    let edit = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    let steps = || state.borrow().sidecars[0].states();
    // From the track's middle to past its left end.
    let drag_left = || {
        let (x, y) = crate::testing::track_middle(&app, SHARE);
        let (at, _) = crate::testing::by_id(&app, SHARE);
        crate::testing::drag(&app, &[(x, y), (x - 10.0, y), (at.x - 20.0, y)]);
        crate::testing::settle(&app);
    };
    let typed = |text: &str| {
        let (at, size) = crate::testing::slider_field(&app, SHARE);
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        crate::testing::type_text(&app, text);
        crate::testing::press(&app, Key::Return);
        crate::testing::settle(&app);
    };
    let down = |n: usize| {
        for _ in 0..n {
            crate::testing::press(&app, Key::DownArrow);
        }
        crate::testing::settle(&app);
    };

    // At no Amount: a drag, the keys, and a typed number stop at 0.
    assert_eq!(app.get_output_sharpen_amount(), 0.0);
    assert_eq!(lowest(), 0.0);
    drag_left();
    assert_eq!(share(), 0.0, "a drag stops at 0");
    down(3);
    crate::testing::press(&app, "-");
    assert_eq!(share(), 0.0, "the keys stop at 0");
    typed("-50");
    assert_eq!(share(), 0.0, "a typed take stops at 0");
    // Switched off, the same.
    app.set_output_sharpen_amount(0.4);
    app.set_output_sharpen_enabled(false);
    crate::testing::settle(&app);
    assert_eq!(lowest(), 0.0, "switched off");

    // With an Amount, the whole range.
    app.set_output_sharpen_enabled(true);
    app.invoke_view_changed();
    rest();
    crate::testing::settle(&app);
    assert_eq!(lowest(), -1.0);
    drag_left();
    assert_eq!(share(), -1.0, "a drag reaches -100");
    typed("-50");
    rest();
    assert_eq!(share(), -0.5);
    assert_eq!(edit().adjustments[0].look.detail.output_sharpen, -0.5);

    // The take kept through the Amount's going to 0 and back, each the
    // Amount's step alone.
    let kept = edit();
    let before = steps();
    app.set_output_sharpen_amount(0.0);
    app.invoke_view_changed();
    rest();
    crate::testing::settle(&app);
    assert_eq!(steps(), before + 1, "the Amount's step");
    assert_eq!(lowest(), 0.0);
    assert_eq!(share(), -0.5, "the take shown as it is");
    assert_eq!(edit().adjustments, kept.adjustments, "the take kept");
    // Out of reach, a key down leaves it, a key up brings it to 0.
    let (x, y) = crate::testing::slider_label(&app, SHARE);
    click(&app, x, y);
    down(1);
    assert_eq!(share(), -0.5, "a key down leaves a take out of reach");
    app.set_output_sharpen_amount(0.4);
    app.invoke_view_changed();
    rest();
    crate::testing::settle(&app);
    assert_eq!(steps(), before + 2, "the Amount's step");
    assert_eq!(edit(), kept, "the edit as it was");
    assert_eq!(lowest(), -1.0);
    app.set_output_sharpen_amount(0.0);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::UpArrow);
    crate::testing::settle(&app);
    assert_eq!(share(), 0.0, "a key up brings a take into reach");
}

/// A look change while a tool is in hand hides the overlay and
/// drops the toggle kept for the tool going down, so it does not
/// come back over the edit.
#[test]
fn a_look_change_with_a_tool_in_hand_leaves_nothing_to_bring_it_back() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    app.set_show_mask(true);
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert!(state.borrow().develop.placing.is_some());
    assert_eq!(state.borrow().develop.show_mask_kept, Some(true));
    app.set_shadows(0.4);
    app.invoke_view_changed();
    assert!(!app.get_show_mask());
    assert_eq!(state.borrow().develop.show_mask_kept, None);
}

/// A Subject the worker makes again for a patch drawn over it
/// replaces the one held, unasked, and does not turn the overlay
/// on; one asked for does.
#[test]
fn a_subject_made_again_for_a_patch_replaces_the_one_held() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let id = state.borrow().develop.edit.adjustments[0].id;
    let raster = |v: u8| Arc::new(Raster::from_data(1.5, 16, vec![v; 16 * 11]));
    let made = |v: u8| Outcome::Mask {
        key: (id, 0),
        shape: Shape::Subject {},
        file: None,
        raster: raster(v),
        provider: Some("CPU"),
        seconds: 0.1,
        note: None,
        part: None,
    };
    state
        .borrow_mut()
        .develop
        .asked
        .insert((id, 0), Shape::Subject {});
    app.set_show_mask(false);
    crate::panel::deliver::deliver(&app, made(200));
    assert!(app.get_show_mask(), "asked for: shown");
    app.set_show_mask(false);
    crate::panel::deliver::deliver(&app, made(9));
    assert!(!app.get_show_mask(), "made again: not shown");
    // Asked again after a reopen: not shown either.
    {
        let mut st = state.borrow_mut();
        st.develop.asked.insert((id, 0), Shape::Subject {});
        st.develop.quiet.insert((id, 0));
    }
    crate::panel::deliver::deliver(&app, made(9));
    assert!(!app.get_show_mask(), "asked again: not shown");
    assert!(state.borrow().develop.quiet.is_empty());
    let st = state.borrow();
    let (shape, held) = &st.develop.learned[&(id, 0)];
    assert_eq!(*shape, Shape::Subject {});
    assert!(held.data().iter().all(|&v| v == 9));
}

/// Every open asks for the rasters held again, so the worker, which
/// starts the open afresh, knows it gave them and a fill drawn after
/// is noticed. The same frame again keeps them drawn meanwhile;
/// another copy of the same file lets them go.
#[test]
fn every_open_asks_for_the_learned_rasters_again() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let mut st = state.borrow_mut();
    let st = &mut *st;
    let mut edit = Edit::default();
    edit.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        name: "Subject 1".into(),
        enabled: true,
        mask: greycard_edit::mask::Mask {
            components: vec![greycard_edit::mask::Component {
                shape: Shape::Subject {},
                ..Default::default()
            }],
            invert: false,
            ..Default::default()
        },
        look: Default::default(),
        opacity: 1.0,
    });
    st.develop.edit = edit.clone();
    let held = |st: &mut State| {
        st.develop.learned.insert(
            (1, 0),
            (
                Shape::Subject {},
                Arc::new(Raster::from_data(1.5, 16, vec![9; 16 * 11])),
            ),
        );
        st.develop.asked.insert((2, 0), Shape::Subject {});
    };
    let open = |st: &mut State, version: Option<&str>| {
        st.cells[0].version = version.map(Arc::from);
        let _ = crate::panel::browser::open_job(st, &app, 0, edit.clone());
        (st.develop.learned.len(), st.develop.asked.len())
    };
    open(st, Some("a"));
    held(st);
    assert_eq!(
        open(st, Some("a")),
        (1, 0),
        "the same copy again: still drawn"
    );
    let (locals, wants) = bake_locals(
        &edit,
        &mut st.develop.rasters,
        &mut st.develop.learned,
        1.5,
        None,
    );
    assert!(
        locals[0].rasters[0].is_some(),
        "drawn while it is asked for"
    );
    assert!(wants.is_empty());
    assert_eq!(
        reasks_due(st),
        vec![((1, 0), Shape::Subject {})],
        "asked again"
    );
    // Switched off at the reopen: not asked for yet, and not let go.
    st.develop.edit.adjustments[0].mask.components[0].enabled = false;
    assert!(reasks_due(st).is_empty());
    assert!(st.develop.reasks.contains(&(1, 0)));
    // On again: asked for then.
    st.develop.edit.adjustments[0].mask.components[0].enabled = true;
    assert_eq!(reasks_due(st), vec![((1, 0), Shape::Subject {})]);
    // Sent as held: quiet. The user's own ask after, of a new shape
    // for the key, is not; nor one sent while it was still due.
    mask_sent(st, (1, 0), &Shape::Subject {});
    assert!(st.develop.reasks.is_empty());
    assert!(st.develop.quiet.contains(&(1, 0)));
    let sky = Shape::Sky { picks: Vec::new() };
    mask_sent(st, (1, 0), &sky);
    assert!(st.develop.quiet.is_empty(), "the user's ask after");
    st.develop.reasks.insert((1, 0));
    mask_sent(st, (1, 0), &sky);
    assert!(st.develop.quiet.is_empty(), "the user's ask while due");
    assert!(st.develop.reasks.is_empty());
    held(st);
    assert_eq!(open(st, Some("b")), (0, 0), "the other copy");
    assert!(st.develop.reasks.is_empty());
    let (_, wants) = bake_locals(
        &edit,
        &mut st.develop.rasters,
        &mut st.develop.learned,
        1.5,
        None,
    );
    assert_eq!(wants, vec![((1, 0), Shape::Subject {})]);
}

/// A refined mask is made once and kept while nothing it is made
/// from moves, its brush painted a stroke at a time as the window
/// paints it: not again on the next frame, made again for a new
/// stroke, a new Refine edge, an exposure, or a new picture, and let
/// go with its Refine edge.
#[test]
fn a_refined_mask_is_made_again_only_when_its_making_moves() {
    let image = greycard_core::image::WorkingImage {
        width: 60,
        height: 40,
        data: (0..60 * 40 * 3)
            .map(|k| (k / 3 % 60) as f32 / 60.0)
            .collect(),
    };
    let picture = Arc::new(greycard_render::refine::mask_picture(&image));
    let mut stroke =
        greycard_edit::brush::Stroke::new(greycard_edit::brush::Op::Add, 0.1, 0.5, 1.0);
    stroke.points = vec![[0.3, 0.3], [0.5, 0.35]];
    let mut edit = Edit::default();
    edit.adjustments.push(Adjustment {
        id: 7,
        mask: Mask {
            components: vec![greycard_edit::mask::Component {
                shape: Shape::Brush {
                    strokes: vec![stroke],
                },
                ..Default::default()
            }],
            refine: 0.5,
            ..Default::default()
        },
        ..Default::default()
    });
    let aspect = 40.0 / 60.0;
    let mut rasters = HashMap::new();
    let mut learned = HashMap::new();
    let mut cache = HashMap::new();
    let mut made = |edit: &Edit, picture: &Arc<MaskPicture>, exposure: f32| {
        let (mut locals, _) = bake_locals(edit, &mut rasters, &mut learned, aspect, None);
        refine_locals(
            edit,
            &mut locals,
            &mut cache,
            Some(picture),
            aspect,
            exposure,
            exposure + 0.8,
        );
        locals[0].refined.clone()
    };
    let first = made(&edit, &picture, 0.0).expect("refined");
    let again = made(&edit, &picture, 0.0).expect("refined");
    assert!(Arc::ptr_eq(&first.0, &again.0), "kept the next frame");
    let brighter = made(&edit, &picture, 1.0).expect("refined");
    assert!(!Arc::ptr_eq(&first.0, &brighter.0), "an exposure");
    let Shape::Brush { strokes } = &mut edit.adjustments[0].mask.components[0].shape else {
        unreachable!()
    };
    strokes[0].points.push([0.6, 0.5]);
    let stroked = made(&edit, &picture, 1.0).expect("refined");
    assert!(!Arc::ptr_eq(&brighter.0, &stroked.0), "a stroke");
    let kept = made(&edit, &picture, 1.0).expect("refined");
    assert!(Arc::ptr_eq(&stroked.0, &kept.0), "kept after the stroke");
    edit.adjustments[0].mask.refine = 0.7;
    let moved = made(&edit, &picture, 1.0).expect("refined");
    assert!(!Arc::ptr_eq(&kept.0, &moved.0), "a new Refine edge");
    let other = Arc::new(greycard_render::refine::mask_picture(&image));
    let anew = made(&edit, &other, 1.0).expect("refined");
    assert!(!Arc::ptr_eq(&moved.0, &anew.0), "a new picture");
    edit.adjustments[0].mask.refine = 0.0;
    edit.adjustments[0].mask.gaps = 0.002;
    let closed = made(&edit, &other, 1.0).expect("filled with no Refine edge");
    let kept = made(&edit, &other, 1.0).expect("filled");
    assert!(Arc::ptr_eq(&closed.0, &kept.0), "kept the next frame");
    edit.adjustments[0].mask.levels = [0.0, 0.5];
    let leveled = made(&edit, &other, 1.0).expect("leveled");
    assert!(!Arc::ptr_eq(&closed.0, &leveled.0), "new Levels");
    edit.adjustments[0].mask.shift = 0.002;
    let grown = made(&edit, &other, 1.0).expect("grown");
    assert!(!Arc::ptr_eq(&leveled.0, &grown.0), "a new Grow / shrink");
    let mask = &mut edit.adjustments[0].mask;
    (mask.shift, mask.levels, mask.gaps) = (0.0, greycard_edit::mask::LEVEL, 0.0);
    assert!(made(&edit, &other, 1.0).is_none());
    assert!(cache.is_empty());
}

/// A drag of Grow / shrink, Levels, or Fill gaps works on the first half
/// of the mask as it was made, any other change makes that again, and it
/// is kept for the mask last made alone.
#[test]
fn a_masks_first_half_is_kept_while_what_follows_it_moves() {
    let picture = Arc::new(greycard_render::refine::mask_picture(
        &greycard_core::image::WorkingImage {
            width: 60,
            height: 40,
            data: (0..60 * 40 * 3).map(|k| (k % 7) as f32 / 7.0).collect(),
        },
    ));
    let aspect = 40.0 / 60.0;
    let mask = Mask {
        components: vec![greycard_edit::mask::Component {
            shape: Shape::Linear {
                from: [0.3, 0.3],
                to: [0.6, 0.3],
                curvature: 0.0,
            },
            ..Default::default()
        }],
        refine: 0.3,
        ..Default::default()
    };
    let both = [7, 8].map(|id| Adjustment {
        id,
        mask: mask.clone(),
        ..Default::default()
    });
    let mut edit = Edit {
        adjustments: both.into(),
        ..Default::default()
    };
    let mut cache = HashMap::new();
    let mut made = |edit: &Edit| {
        let (mut locals, _) =
            bake_locals(edit, &mut HashMap::new(), &mut HashMap::new(), aspect, None);
        refine_locals(
            edit,
            &mut locals,
            &mut cache,
            Some(&picture),
            aspect,
            0.0,
            0.0,
        );
        [7, 8].map(|id| cache[&id].edged.as_ref().map(|e| e.0.clone()))
    };
    let [None, Some(first)] = made(&edit) else {
        panic!("one kept, the last")
    };
    let changes: [fn(&mut Mask); 3] = [
        |m| m.shift = 0.01,
        |m| m.levels = [0.2, 0.7],
        |m| m.gaps = 0.002,
    ];
    for change in changes {
        change(&mut edit.adjustments[1].mask);
        let [None, Some(kept)] = made(&edit) else {
            panic!("one kept, the last")
        };
        assert!(Arc::ptr_eq(&first, &kept));
    }
    edit.adjustments[1].mask.refine = 0.6;
    let [None, Some(anew)] = made(&edit) else {
        panic!("one kept, the last")
    };
    assert!(!Arc::ptr_eq(&first, &anew), "a new Refine edge");
    edit.adjustments[0].mask.shift = 0.01;
    let [Some(_), None] = made(&edit) else {
        panic!("the first mask's now")
    };
}

/// A brush baked again with its strokes as they were, while the
/// last frame's locals are still held (the renderer's key, the
/// scopes'), is the same mask: not copied, so no key misses and an
/// idle window settles. A new point, or a new aspect, is a new one.
#[test]
fn a_brush_baked_again_unchanged_is_the_same_mask() {
    let mut stroke =
        greycard_edit::brush::Stroke::new(greycard_edit::brush::Op::Add, 0.1, 0.5, 1.0);
    stroke.points = vec![[0.3, 0.3], [0.5, 0.35]];
    let mut edit = Edit::default();
    edit.adjustments.push(Adjustment {
        id: 7,
        mask: Mask {
            components: vec![greycard_edit::mask::Component {
                shape: Shape::Brush {
                    strokes: vec![stroke],
                },
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    });
    let mut rasters = HashMap::new();
    let mut learned = HashMap::new();
    let mut bake =
        |edit: &Edit, aspect: f32| bake_locals(edit, &mut rasters, &mut learned, aspect, None).0;
    let held = bake(&edit, 2.0 / 3.0);
    let again = bake(&edit, 2.0 / 3.0);
    assert_eq!(held, again, "the same mask the next frame");
    let (a, b) = (
        held[0].rasters[0].as_ref().unwrap(),
        again[0].rasters[0].as_ref().unwrap(),
    );
    assert!(Arc::ptr_eq(&a.0, &b.0), "not copied");
    // A stroke begun with no points yet leaves the raster as it was
    // (the mask beside it is another, holding the stroke).
    let Shape::Brush { strokes } = &mut edit.adjustments[0].mask.components[0].shape else {
        unreachable!()
    };
    strokes.push(greycard_edit::brush::Stroke::default());
    assert_eq!(
        bake(&edit, 2.0 / 3.0)[0].rasters,
        held[0].rasters,
        "an empty stroke"
    );
    let Shape::Brush { strokes } = &mut edit.adjustments[0].mask.components[0].shape else {
        unreachable!()
    };
    strokes[1].points.push([0.6, 0.5]);
    let stroked = bake(&edit, 2.0 / 3.0);
    assert_ne!(stroked, held, "a stroke");
    assert_eq!(bake(&edit, 2.0 / 3.0), stroked, "kept after the stroke");
    assert_ne!(bake(&edit, 0.75), stroked, "a new aspect");
}

/// The window's frame with a brush on the open frame, as the
/// rendering notifier runs it: bake, draw, analyze. Once the first
/// analysis lands, a frame with nothing changed draws nothing and
/// asks no scope read back, so nothing asks for the next frame.
/// Checked where there is a GPU.
#[test]
fn an_idle_frame_with_a_brush_settles() {
    use crate::render::{Renderer, View};
    use greycard_gpu::wgpu::PollType;
    use greycard_viewport::scope::Scope;
    let Some((device, queue)) = greycard_viewport::testing::device("idle brush") else {
        return;
    };
    let mut stroke =
        greycard_edit::brush::Stroke::new(greycard_edit::brush::Op::Add, 0.1, 0.5, 1.0);
    stroke.points = vec![[0.3, 0.3], [0.5, 0.35]];
    let mut edit = Edit::default();
    edit.adjustments.push(Adjustment {
        id: 3,
        mask: Mask {
            components: vec![greycard_edit::mask::Component {
                shape: Shape::Brush {
                    strokes: vec![stroke],
                },
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    });
    let n = 64usize;
    let image = greycard_core::image::WorkingImage {
        width: n,
        height: n,
        data: vec![0.2; n * n * 3],
    };
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&greycard_render::halves::Halves::from_image(&image, None));
    let (mut rasters, mut learned) = (HashMap::new(), HashMap::new());
    // One frame: whether it drew, and whether a read back is out.
    let mut frame = |renderer: &mut Renderer| {
        let mut view = View::blank();
        view.center = (n as f32 / 2.0, n as f32 / 2.0);
        view.plane = (n as f32, n as f32);
        view.frame_size = (n as f32, n as f32);
        view.locals = bake_locals(&edit, &mut rasters, &mut learned, 1.0, None).0;
        let (_, drew) = renderer.render(n as u32, n as u32, &view);
        let (_, in_flight) = renderer.analyze(&view, Scope::Rgb, None);
        (drew, in_flight)
    };
    let mut settled = false;
    for _ in 0..100 {
        if !frame(&mut renderer).1 {
            settled = true;
            break;
        }
        let _ = device.poll(PollType::wait_indefinitely());
    }
    assert!(settled, "the first analysis lands");
    for i in 0..5 {
        assert_eq!(frame(&mut renderer), (false, false), "idle frame {i}");
    }
}

/// Picking another mask keeps today's rule: the look on show is
/// that mask's own, and nothing hides the overlay.
#[test]
fn choosing_another_mask_leaves_the_overlay_as_it_was() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    app.set_exposure(0.5);
    app.invoke_view_changed();
    app.set_show_mask(true);
    app.invoke_target_changed(2);
    app.invoke_view_changed();
    assert!(app.get_show_mask());
}

/// A mask picked with the panel's read-back unlike the stored look
/// (a local white in f64, on or kept while off, and an empty curve
/// from a foreign sidecar) does not hide at the first toggle; the
/// white balance's own switch, a look control, does.
#[test]
fn a_stored_look_the_panel_reads_back_differently_does_not_hide() {
    use greycard_edit::white::LocalWhite;
    let (temperature, tint) = (5123.4567, 0.0031);
    // On, and switched off with the light kept.
    for white in [
        LocalWhite::Absolute { temperature, tint },
        LocalWhite::Kept { temperature, tint },
    ] {
        let app = window(1);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        state.borrow_mut().develop.edit.adjustments[0]
            .look
            .white_balance = white;
        state.borrow_mut().develop.edit.adjustments[0]
            .look
            .curves
            .red = Vec::new();
        app.invoke_target_changed(1);
        app.set_show_mask(true);
        app.invoke_view_changed();
        assert!(app.get_show_mask(), "{white:?}");
        // The white balance's switch is a look control: it hides it.
        app.set_local_wb_on(!app.get_local_wb_on());
        app.invoke_local_wb_toggled();
        assert!(!app.get_show_mask(), "{white:?}");
    }
}

/// An undo or a history click that changes only the look rewrites
/// the panel; showing the overlay after it is not a look edit.
#[test]
fn a_restored_look_is_not_taken_for_an_edit() {
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
        slint::platform::update_timers_and_animations();
    };
    for by_history in [false, true] {
        let app = window(1);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        app.invoke_target_changed(1);
        settle();
        app.set_show_mask(true);
        app.set_exposure(0.5);
        app.invoke_view_changed();
        settle();
        assert!(!app.get_show_mask(), "the look slider hides it");
        if by_history {
            app.invoke_history_clicked(1);
        } else {
            app.invoke_undo();
        }
        assert_eq!(app.get_exposure(), 0.0, "the look was restored");
        app.set_show_mask(true);
        app.invoke_view_changed();
        assert!(app.get_show_mask(), "showing it after a restore stays");
        app.set_mask_feather(0.2);
        app.invoke_view_changed();
        assert!(app.get_show_mask());
    }
}

/// The left bar: the navigator, the snapshots and the history,
/// and the width the viewport begins at.
const LEFT_BAR: f32 = 240.0;

/// A fetch that failed is remembered, and the status line turns a
/// Subject to the original (the choice itself is the engine's,
/// `ai::step`).
#[test]
fn a_failed_fetch_is_remembered_and_turns_a_subject_to_the_original() {
    use greycard_ai::SUBJECT_WEBGPU;
    let mut failed = Vec::new();
    let status = fetch_failed(&mut failed, SUBJECT_WEBGPU.id, SUBJECT_WEBGPU.name, "404");
    assert!(
        status.contains("GPU Subject model could not be fetched"),
        "{status}"
    );
    assert!(status.contains("original"), "{status}");
    assert_eq!(failed, [SUBJECT_WEBGPU.id]);
}

/// The sheet's note says who publishes the model.
#[test]
fn the_offer_says_who_publishes_the_model() {
    let ours = crate::panel::assets::model_note(&greycard_ai::SUBJECT_WEBGPU);
    assert!(ours.contains("greycard's faster copy"), "{ours}");
    assert!(ours.contains("MIT"), "{ours}");
    let theirs = crate::panel::assets::model_note(&greycard_ai::SUBJECT);
    assert!(theirs.contains("Its own license"), "{theirs}");
}

/// The overlay is drawn in view pixels off a shape that knows
/// nothing of the window: a handle lands wherever the shape does,
/// which under a zoom or a pan is off the picture altogether, at
/// a negative x. The viewport clips, so a handle that far out is
/// neither drawn nor pressable over the left bar, which owns its
/// own clicks.
#[test]
fn a_handle_off_the_picture_does_not_take_the_left_bars_clicks() {
    let app = window(1);
    app.set_mask_kind("Linear".into());
    let grabbed = Rc::new(Cell::new(false));
    {
        let grabbed = grabbed.clone();
        app.on_mask_grabbed(move |_, _| grabbed.set(true));
    }
    // A handle at these view pixels sits at `edge_l + LEFT_BAR + x` of the
    // window, so a negative x is over the left bar.
    let left = app.get_edge_l() + LEFT_BAR;
    let at = |x: f32| {
        app.set_mask_handles(ModelRc::new(VecModel::from(vec![Pt { x, y: 400.0 }])));
        grabbed.set(false);
        click(&app, left + x, crate::testing::TOP_BAR + 400.0);
        grabbed.get()
    };
    assert!(!at(-180.0), "a handle over the left bar took a click");
    // The same handle on the picture is pressable, so the test is
    // about the clip and not about the wiring.
    assert!(at(360.0), "a handle on the picture is not pressable");
}

/// A handle's press tells `mask-grabbed` whether Shift was held,
/// from the pointer event itself.
#[test]
fn a_handles_press_reports_shift() {
    use slint::platform::{Key, WindowEvent};
    let app = window(1);
    app.set_mask_kind("Linear".into());
    app.set_mask_handles(ModelRc::new(VecModel::from(vec![Pt {
        x: 360.0,
        y: 400.0,
    }])));
    let held = Rc::new(Cell::new(None));
    {
        let held = held.clone();
        app.on_mask_grabbed(move |_, shift| held.set(Some(shift)));
    }
    let shift = |down: bool| {
        let text = Key::Shift.into();
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    let left = app.get_edge_l() + LEFT_BAR;
    shift(true);
    click(&app, left + 360.0, crate::testing::TOP_BAR + 400.0);
    shift(false);
    assert_eq!(held.get(), Some(true), "Shift held at the press");
    click(&app, left + 360.0, crate::testing::TOP_BAR + 400.0);
    assert_eq!(held.get(), Some(false), "a plain press");
}

/// Sky from its button is made whole, like Subject; on a chosen sky
/// the same button is Pick, which puts the tool in hand and takes
/// clicks as picks on that sky, a right click a negative one,
/// rather than adding a second sky; and the button again puts the
/// tool down.
#[test]
fn a_sky_comes_from_its_button_and_takes_picks() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Sky".into(), "Add".into());
    {
        let st = state.borrow();
        assert_eq!(st.develop.target, Some(0));
        assert_eq!(
            st.develop.edit.adjustments[0].mask.components,
            vec![Component {
                shape: Shape::Sky { picks: Vec::new() },
                mode: Mode::Add,
                invert: false,
                enabled: true,
            }]
        );
        assert!(st.develop.placing.is_none());
    }
    assert_eq!(app.get_component_kind(), "Sky");
    assert_eq!(app.get_status(), "finding the sky...");

    app.invoke_add_shape("Sky".into(), "Add".into());
    assert_eq!(app.get_placing(), "Sky");
    assert!(app.get_placing_into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    app.invoke_place_pressed(320.0, 260.0, true);
    app.invoke_place_released();
    {
        let st = state.borrow();
        let components = &st.develop.edit.adjustments[0].mask.components;
        assert_eq!(components.len(), 1, "a pick is not a second sky");
        let Shape::Sky { picks } = &components[0].shape else {
            panic!("{:?}", components[0].shape)
        };
        assert_eq!(
            picks.iter().map(|p| p.positive).collect::<Vec<_>>(),
            vec![true, false]
        );
        assert!(st.develop.placing.is_some(), "the tool stays in hand");
    }
    app.invoke_add_shape("Sky".into(), "Add".into());
    assert!(app.get_placing().is_empty());
    assert!(state.borrow().develop.placing.is_none());

    // The test's state has no SAM: Pick says a click that adds sky
    // needs it.
    app.invoke_add_shape("Sky".into(), "Add".into());
    assert!(app.get_status().contains("needs the Object model"));
    app.invoke_add_shape("Sky".into(), "Add".into());
    // The gate found no sky: an empty raster made for it. Pick does
    // not take the tool, and says why.
    {
        let mut st = state.borrow_mut();
        let id = st.develop.edit.adjustments[0].id;
        let shape = st.develop.edit.adjustments[0].mask.components[0]
            .shape
            .clone();
        let empty = Arc::new(Raster::from_data(1.5, 16, vec![0u8; 16 * 11]));
        st.develop.learned.insert((id, 0), (shape, empty));
    }
    app.invoke_add_shape("Sky".into(), "Add".into());
    assert!(app.get_placing().is_empty());
    assert!(state.borrow().develop.placing.is_none());
    assert_eq!(app.get_status(), "no sky found in this picture");
}

#[test]
fn pick_on_a_sky_says_what_it_can_do() {
    assert!(sky_pick(true, true).is_err());
    assert!(sky_pick(true, false).is_err());
    assert!(
        sky_pick(false, false)
            .unwrap()
            .contains("needs the Object model")
    );
    assert_eq!(sky_pick(false, true), Ok(placing_hint("Sky")));
}

/// The look sections on the Masks tab are headed with the chosen
/// adjustment's name, as it is renamed; Global's are not.
#[test]
fn the_look_sections_are_headed_with_the_chosen_adjustment() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Color".into(), "Add".into());
    let second = app.get_target_name();
    assert!(!second.is_empty());
    app.invoke_target_changed(1);
    let first = app.get_target_name();
    assert_eq!(first, app.get_adjustment_name());
    assert_ne!(first, second);
    app.set_adjustment_name("Warm the far hillside".into());
    app.invoke_renamed();
    assert_eq!(app.get_target_name(), "Warm the far hillside");
    // A name, so shown as typed, never set in the titles' capitals.
    let typed = crate::testing::count_labeled(&app, "Warm the far hillside");
    assert!(typed > 0);
    assert_eq!(
        crate::testing::count_labeled(&app, "WARM THE FAR HILLSIDE"),
        0
    );
    // Never a bare title: a name blanked in the field is not
    // taken, and a blank one from a sidecar is its place.
    app.set_adjustment_name("   ".into());
    app.invoke_renamed();
    assert!(!app.get_target_name().trim().is_empty());
    assert_eq!(heading_name(" ", 1), "Adjustment 2");
    assert_eq!(heading_name(" Sky 3 ", 1), "Sky 3");
    app.invoke_target_changed(0);
    assert_eq!(app.get_target_name(), "");
}

/// The chosen shape's card is numbered in row order only when its
/// kind repeats in the mask.
#[test]
fn the_shape_card_is_numbered_when_its_kind_repeats() {
    let one = |shape| Component {
        shape,
        mode: Mode::Add,
        invert: false,
        enabled: true,
    };
    let mask = Mask {
        components: vec![
            one(Shape::of_kind("Radial")),
            one(Shape::LUMINANCE),
            one(Shape::of_kind("Radial")),
        ],
        invert: false,
        ..Default::default()
    };
    assert_eq!(component_heading(&mask, 0), "Radial 1");
    assert_eq!(component_heading(&mask, 1), "Luminance");
    assert_eq!(component_heading(&mask, 2), "Radial 2");
    assert_eq!(component_heading(&mask, 3), "");
}

/// The range masks from the panel: a button makes one whole, its
/// sliders are its window both ways, a color one puts the dropper
/// in hand, and Skin puts the window at the skin hue.
#[test]
fn the_range_masks_come_from_their_buttons_and_live_in_their_sliders() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    {
        let st = state.borrow();
        assert_eq!(st.develop.target, Some(0));
        assert_eq!(
            st.develop.edit.adjustments[0].mask.components[0].shape,
            Shape::LUMINANCE
        );
    }
    assert_eq!(app.get_component_kind(), "Luminance");
    assert!(app.get_picking().is_empty(), "no dropper for a luminance");
    assert_eq!(app.get_lum_low(), 0.7);
    // The sliders are the shape.
    app.set_lum_low(0.5);
    app.set_lum_high_feather(0.2);
    let read = |app: &App| {
        let st = state.borrow();
        read_edit(app, &st.develop.edit, st.develop.target)
    };
    assert_eq!(
        read(&app).adjustments[0].mask.components[0].shape,
        Shape::Luminance {
            low: 0.5,
            high: 1.0,
            low_feather: 0.1,
            high_feather: 0.2,
        }
    );
    // A color range intersected with it: at the skin, with the
    // dropper in hand to move it.
    app.set_lum_low(0.5);
    app.invoke_add_shape("Color".into(), "Intersect".into());
    assert_eq!(app.get_picking(), "Range");
    assert_eq!(app.get_component(), 1);
    assert_eq!(app.get_component_kind(), "Color");
    let edit = read(&app);
    let mask = &edit.adjustments[0].mask;
    assert_eq!(mask.components[1].shape, Shape::skin());
    assert_eq!(mask.components[1].mode, Mode::Intersect);
    // The luminance kept what its sliders said when it was left.
    let Shape::Luminance { low, .. } = mask.components[0].shape else {
        panic!("{:?}", mask.components[0].shape)
    };
    assert_eq!(low, 0.5);
    // The hue slider moves it; its default (the skin hue) is the
    // way back.
    app.set_range_hue(200.0);
    let Shape::Color { hue, .. } = read(&app).adjustments[0].mask.components[1].shape else {
        panic!()
    };
    assert_eq!(hue, 200.0);
    app.set_range_hue(greycard_edit::mask::SKIN_HUE);
    assert_eq!(
        read(&app).adjustments[0].mask.components[1].shape,
        Shape::skin()
    );
    // A fade longer than the floor is read as the floor: it cannot
    // run under no chroma.
    app.set_range_chroma(0.02);
    app.set_range_chroma_feather(0.05);
    let Shape::Color {
        chroma,
        chroma_feather,
        ..
    } = read(&app).adjustments[0].mask.components[1].shape
    else {
        panic!()
    };
    assert_eq!((chroma, chroma_feather), (0.02, 0.02));
    // Back to the luminance: its own numbers on the sliders.
    app.invoke_component_changed(0);
    assert_eq!(app.get_component_kind(), "Luminance");
    assert_eq!(app.get_lum_low(), 0.5);
    assert_eq!(app.get_lum_high_feather(), 0.2);
    // High under Low is read as High at Low.
    app.set_lum_low(0.8);
    app.set_lum_high(0.2);
    let Shape::Luminance { low, high, .. } = read(&app).adjustments[0].mask.components[0].shape
    else {
        panic!()
    };
    assert_eq!((low, high), (0.8, 0.8));
}

/// "New mask" starts a mask with no shape; a made-at-once shape
/// (as `add_shape` used to add straight from `add_adjustment`)
/// goes into it exactly the same way. The button reading the
/// layout is its own test below.
#[test]
fn a_new_mask_starts_empty_and_takes_its_first_shape_from_add_a_shape() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    {
        let st = state.borrow();
        assert_eq!(st.develop.target, Some(0));
        assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
        // Named while empty, never a blank row: `show_names`
        // reads `Adjustment.name` raw, with no fallback of its
        // own for an empty one.
        assert_eq!(st.develop.edit.adjustments[0].name, "Mask 1");
    }
    assert_eq!(
        app.get_adjustment_names()
            .iter()
            .collect::<Vec<slint::SharedString>>(),
        vec![
            slint::SharedString::from("Global"),
            slint::SharedString::from("Mask 1"),
        ]
    );
    assert_eq!(app.get_component_kind(), "");
    app.invoke_add_shape("Sky".into(), "Add".into());
    assert_eq!(app.get_component_kind(), "Sky");
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments[0].mask.components,
        vec![Component {
            shape: Shape::Sky { picks: Vec::new() },
            mode: Mode::Add,
            invert: false,
            enabled: true,
        }]
    );
    // Named for its first shape now, as a made-at-once shape from
    // the old `add_adjustment` always was ("Sky 1", not "Mask 1").
    assert_eq!(st.develop.edit.adjustments[0].name, "Sky 1");
}

/// A shape's mode is always Add when it is the mask's first, even
/// with Subtract or Intersect left over on the row from a shape
/// added to some other mask: there is nothing before it to join,
/// take from or intersect with, and a first shape read as
/// anything but Add evaluates to nothing everywhere the mask is
/// not inverted, silently doing nothing.
#[test]
fn a_masks_first_shape_is_always_add_whatever_the_row_says() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Subtract".into());
    {
        let st = state.borrow();
        assert_eq!(
            st.develop.edit.adjustments[0].mask.components[0].mode,
            Mode::Add
        );
        assert_eq!(
            st.develop.edit.adjustments[0].mask.components[0]
                .mode
                .sign(),
            "+"
        );
    }
    // Left on Subtract for the next mask's first shape too.
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Subtract".into());
    {
        let st = state.borrow();
        assert_eq!(
            st.develop.edit.adjustments[1].mask.components[0].mode,
            Mode::Add
        );
        assert_eq!(
            st.develop.edit.adjustments[1]
                .mask
                .at_with(0.5, 0.5, |_, _, _| 1.0),
            1.0
        );
    }
    // A dragged (not made-at-once) first shape is Add as well.
    app.invoke_new_mask();
    app.invoke_add_shape("Linear".into(), "Subtract".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_dragged(600.0, 500.0);
    app.invoke_place_released();
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments.len(),
        3,
        "the drag was far enough to be drawn, not abandoned"
    );
    assert_eq!(
        st.develop.edit.adjustments[2].mask.components[0].mode,
        Mode::Add
    );
}

/// A placed shape (not one made whole) abandoned without a drag,
/// the would-have-been first shape of a mask "New mask" just made
/// and nothing has touched since, takes the mask with it: the
/// same nothing a fresh adjustment left behind before "New mask"
/// gave a mask no shape yet a target of its own.
#[test]
fn an_abandoned_first_shape_in_a_new_mask_leaves_no_empty_mask_behind() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    let st = state.borrow();
    assert!(
        st.develop.edit.adjustments.is_empty(),
        "an empty mask, untouched since New mask, should not linger: {:?}",
        st.develop.edit.adjustments
    );
    assert_eq!(st.develop.target, None);
}

/// The same abandoned first shape, but the mask's look was
/// touched first (an Exposure moved): the mask stays, empty look
/// and all, since a look's worth of work is never silently
/// dropped along with a shape that never landed.
#[test]
fn a_masks_look_touched_before_an_abandoned_first_shape_keeps_the_mask() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.set_exposure(1.5);
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments.len(),
        1,
        "the mask stays: its look was touched"
    );
    assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
    assert_eq!(st.develop.edit.adjustments[0].look.light.exposure, 1.5);
}

/// Grow / shrink and Fill gaps where they show 0 px are exactly nothing,
/// so nothing is moved, filled, or written; a length a file has is left
/// as the file has it until its slider moves, whatever its size.
#[test]
fn a_masks_length_under_half_a_pixel_is_nothing() {
    let app = window(1);
    app.set_picture_width(6000);
    let mut edit = Edit::default();
    edit.adjustments.push(Adjustment {
        id: 1,
        ..Default::default()
    });
    let read = |app: &App, edit: &Edit| {
        let mask = &read_edit(app, edit, Some(0)).adjustments[0].mask;
        (mask.shift, mask.gaps)
    };
    let set = |shift: f32, gaps: f32| {
        app.set_mask_shift(shift);
        app.set_mask_gaps(gaps);
    };
    let px = 1.0 / 6000.0;
    for shift in [-0.4 * px, 0.4 * px] {
        set(shift, 0.4 * px);
        assert_eq!(read(&app, &edit), (0.0, 0.0));
    }
    for shift in [-0.6 * px, 0.6 * px] {
        set(shift, 0.6 * px);
        assert_eq!(read(&app, &edit), (shift, 0.6 * px));
    }
    for (shift, gaps) in [(-0.3 * px, 0.3 * px), (0.3 * px, 0.09), (-0.09, 0.09)] {
        let mask = &mut edit.adjustments[0].mask;
        (mask.shift, mask.gaps) = (shift, gaps);
        set(shift, gaps);
        assert_eq!(read(&app, &edit), (shift, gaps));
    }
}

/// The same abandoned first shape, one of the sliders under the mask
/// moved first: the mask stays, with what was set on it.
#[test]
fn a_mask_setting_moved_before_an_abandoned_first_shape_keeps_the_mask() {
    let sliders = [
        "Refine edge",
        "Grow / shrink",
        "Clear below",
        "Full above",
        "Fill gaps",
        "Opacity",
    ];
    for set in sliders {
        let app = window(1);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        match set {
            "Refine edge" => app.set_mask_refine(0.4),
            "Grow / shrink" => app.set_mask_shift(-0.002),
            "Clear below" => app.set_mask_low(0.3),
            "Full above" => app.set_mask_high(0.7),
            "Fill gaps" => app.set_mask_gaps(0.002),
            _ => app.set_mask_opacity(0.6),
        }
        app.invoke_add_shape("Linear".into(), "Add".into());
        app.invoke_place_pressed(300.0, 200.0, false);
        app.invoke_place_released();
        let st = state.borrow();
        assert_eq!(
            st.develop.edit.adjustments.len(),
            1,
            "the mask stays: its {set} was set"
        );
        let a = &st.develop.edit.adjustments[0];
        assert!(a.mask.components.is_empty());
        let mut want = greycard_edit::Mask::default();
        let mut opacity = 1.0;
        match set {
            "Refine edge" => want.refine = 0.4,
            "Grow / shrink" => want.shift = -0.002,
            "Clear below" => want.levels[0] = 0.3,
            "Full above" => want.levels[1] = 0.7,
            "Fill gaps" => want.gaps = 0.002,
            _ => opacity = 0.6,
        }
        assert_eq!((&a.mask, a.opacity), (&want, opacity));
    }
}

/// A mask that once had a shape, emptied again by deleting it
/// (not by an abandoned drag), is never taken by a later abandoned
/// shape: `fresh_mask` cleared the moment the first shape landed,
/// whatever became of it since.
#[test]
fn a_mask_once_emptied_by_deleting_its_shape_is_never_taken_later() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_delete_shape_at(0);
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments.len(), 1);
        assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
    }
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments.len(),
        1,
        "a mask that once had a shape is never taken, however it is emptied since"
    );
    assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
}

/// A shape is named for its kind only once it lands, at the
/// release that finds it drawn — never at the press that merely
/// arms a placing. An abandoned drag (a press with no movement)
/// must not rename a mask it never gave a shape to: `fresh_mask`
/// only tracks the one mask "New mask" most recently left with
/// nothing in it, so a second "New mask" leaves the first one
/// kept regardless of its own look, name or Invert — and it must
/// come out of this with the name "New mask" gave it, not the
/// kind of a shape that never landed.
#[test]
fn an_abandoned_first_shape_does_not_rename_the_mask() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments.len(),
        2,
        "not the tracked fresh mask (the second one is): kept"
    );
    assert_eq!(
        st.develop.edit.adjustments[0].name, "Mask 1",
        "never renamed for a shape that did not land"
    );
    assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
}

/// The same abandoned drag, but the mask's look was touched first,
/// so it is kept even though it is the tracked fresh mask: it must
/// still come out nameless, not wrongly renamed for the shape that
/// never landed, so a later made-at-once shape can still name it.
#[test]
fn a_kept_but_still_nameless_mask_is_named_by_its_next_real_shape() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.set_exposure(1.5);
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    {
        let st = state.borrow();
        assert_eq!(
            st.develop.edit.adjustments.len(),
            1,
            "kept: its look was touched"
        );
        assert_eq!(
            st.develop.edit.adjustments[0].name, "Mask 1",
            "not renamed for the shape that never landed"
        );
        assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
    }
    app.invoke_add_shape("Subject".into(), "Add".into());
    let st = state.borrow();
    assert_eq!(st.develop.edit.adjustments[0].name, "Subject 1");
}

/// The rename a landed, drawn shape gives its mask has to reach
/// the panel's own copy of the name too — the LineEdit, the list,
/// the heading — or a later `read_edit` (any panel action that
/// flushes it, an invert toggle among them) copies the panel's
/// still-stale "Mask N" straight back over it.
#[test]
fn a_drawn_shapes_name_survives_a_later_read_edit() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_dragged(600.0, 500.0);
    app.invoke_place_released();
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments[0].name, "Linear 1");
    }
    app.invoke_invert_shape_toggled(0);
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments[0].name, "Linear 1",
        "a later read_edit must not copy the panel's stale name back over it"
    );
}

/// The same, for a brush's first stroke (the "stays in hand"
/// release path, not the "drawn" one a Linear or a Radial takes).
#[test]
fn a_brush_strokes_name_survives_a_later_read_edit() {
    use crate::testing::press;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Brush".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments[0].name, "Brush 1");
    }
    app.invoke_invert_shape_toggled(0);
    assert_eq!(state.borrow().develop.edit.adjustments[0].name, "Brush 1");

    // Named once, on the stroke that gave it its name: a later
    // stroke on the same brush does not rename it again, so it
    // must not rebuild the shapes list for nothing either. Click
    // the row's own invert to focus it, then take a second
    // stroke; if the list were rebuilt for it, the row (and the
    // focus on it) would be a fresh one, and Space would do
    // nothing.
    let (at, size) = crate::testing::by_id(&app, "AdjustmentsSection::invert-button");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    let inverted_by_click = state.borrow().develop.edit.adjustments[0].mask.components[0].invert;
    app.invoke_place_pressed(320.0, 220.0, false);
    app.invoke_place_released();
    press(&app, " ");
    assert_ne!(
        state.borrow().develop.edit.adjustments[0].mask.components[0].invert,
        inverted_by_click,
        "focus survived the second stroke: Space still reaches the same row"
    );
}

/// A mask "New mask" left renamed by hand, or with its own Invert
/// switched on, is never taken back for an abandoned first shape:
/// "exactly as New mask left it" means the placeholder name and
/// Invert off too, not only no shapes and a default look.
#[test]
fn a_renamed_or_inverted_fresh_mask_is_never_taken_by_an_abandoned_shape() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.set_adjustment_name("Portrait".into());
    app.invoke_renamed();
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    {
        let st = state.borrow();
        assert_eq!(
            st.develop.edit.adjustments.len(),
            1,
            "renamed by hand: kept"
        );
        assert_eq!(st.develop.edit.adjustments[0].name, "Portrait");
    }

    // A second mask, its own Invert switched on instead of a rename.
    app.invoke_new_mask();
    app.set_mask_invert(true);
    app.invoke_add_shape("Linear".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    let st = state.borrow();
    assert_eq!(
        st.develop.edit.adjustments.len(),
        2,
        "Invert switched on: kept"
    );
    assert!(st.develop.edit.adjustments[1].mask.invert);
}

/// A shape's own invert is a switch on its row, not a control only
/// the chosen shape's card shows; toggling it does not need the
/// row to be chosen first.
#[test]
fn a_shapes_invert_is_its_own_row_and_does_not_need_it_chosen() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_add_shape("Color".into(), "Add".into());
    assert_eq!(app.get_component(), 1, "the color just added is chosen");
    // The first row's invert, though the second is chosen.
    app.invoke_invert_shape_toggled(0);
    {
        let st = state.borrow();
        let components = &st.develop.edit.adjustments[0].mask.components;
        assert!(components[0].invert, "the row toggled, not the chosen one");
        assert!(!components[1].invert);
    }
    assert_eq!(
        app.get_shape_invert().iter().collect::<Vec<_>>(),
        vec![true, false]
    );
    app.invoke_invert_shape_toggled(0);
    assert!(!state.borrow().develop.edit.adjustments[0].mask.components[0].invert);
}

/// A shape's own invert is reachable from the keyboard, not only
/// a click: it takes focus as any control does, and Space or
/// Enter toggles it from there.
#[test]
fn a_shapes_invert_is_reachable_from_the_keyboard() {
    use crate::testing::press;
    use slint::platform::Key;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    let (at, size) = crate::testing::by_id(&app, "AdjustmentsSection::invert-button");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert!(
        state.borrow().develop.edit.adjustments[0].mask.components[0].invert,
        "the click both focuses it and toggles it"
    );
    press(&app, " ");
    assert!(
        !state.borrow().develop.edit.adjustments[0].mask.components[0].invert,
        "Space toggles the focused row back"
    );
    press(&app, Key::Return);
    assert!(
        state.borrow().develop.edit.adjustments[0].mask.components[0].invert,
        "Enter toggles it again"
    );
}

/// A brush, an object or a sky left in hand has its
/// `placing.index` invalidated by a delete: deleting the very
/// mask being placed into shifts whatever came after it down to
/// fill the gap, so a stroke taken after the delete would
/// otherwise land in, and rename, an unrelated mask that happened
/// to slide into the deleted one's slot.
#[test]
fn deleting_a_mask_with_a_tool_in_hand_puts_the_tool_down() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    app.invoke_target_changed(1); // choose the first mask ("Mask 1")
    app.invoke_add_shape("Brush".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    assert!(
        state.borrow().develop.placing.is_some(),
        "the brush stays in hand"
    );
    app.invoke_delete_adjustment();
    assert!(
        state.borrow().develop.placing.is_none(),
        "the tool is put down, not left armed for whatever slid into the deleted mask's slot"
    );
    // The remaining mask (the second "New mask") is untouched.
    let st = state.borrow();
    assert_eq!(st.develop.edit.adjustments.len(), 1);
    assert_eq!(st.develop.edit.adjustments[0].name, "Mask 2");
    assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
}

/// Duplicate mask: a copy just below, chosen, its shapes and look
/// the source's under a new mask's name, its learned rasters with
/// it; one step, which one undo takes back.
#[test]
fn duplicate_mask_lands_below_as_one_step() {
    use greycard_edit::brush::Raster;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    // Global on the panel while the mask is set up under it.
    app.invoke_target_changed(0);
    {
        let mut st = state.borrow_mut();
        let a = &mut st.develop.edit.adjustments[0];
        a.mask.components.push(Component {
            shape: Shape::Subject {},
            ..Default::default()
        });
        a.name = "Subject 1".into();
        a.look.light.exposure = 0.4;
        let raster = Arc::new(Raster::from_data(1.5, 4, vec![9; 24]));
        st.develop
            .learned
            .insert((1, 0), (Shape::Subject {}, raster));
    }
    app.invoke_target_changed(1);
    app.invoke_new_mask();
    app.invoke_mask_duplicated(0);
    let names = |state: &Rc<Shared>| -> Vec<String> {
        let st = state.borrow();
        st.develop
            .edit
            .adjustments
            .iter()
            .map(|a| a.name.clone())
            .collect()
    };
    assert_eq!(names(&state), ["Subject 1", "Subject 3", "Mask 2"]);
    {
        let st = state.borrow();
        let (a, b) = (
            &st.develop.edit.adjustments[0],
            &st.develop.edit.adjustments[1],
        );
        assert_eq!((&b.mask, &b.look), (&a.mask, &a.look));
        assert_eq!(b.look.light.exposure, 0.4);
        assert_eq!(st.develop.target, Some(1));
        assert!(
            st.develop.learned.contains_key(&(3, 0)),
            "its raster carried"
        );
        assert_eq!(
            st.sidecars[0].current().adjustments.len(),
            3,
            "recorded at once"
        );
    }
    assert_eq!(app.get_target(), 2);
    assert_eq!(app.get_adjustment_name(), "Subject 3");
    let top = app.get_history_rows().row_data(0).unwrap().name;
    assert_eq!(top, "Subject 3 added");
    app.invoke_undo();
    assert_eq!(names(&state), ["Subject 1", "Mask 2"]);
    // Past the end, nothing.
    app.invoke_mask_duplicated(7);
    assert_eq!(names(&state), ["Subject 1", "Mask 2"]);
}

/// With no mask chosen, "New mask" is there and nothing offers a
/// shape yet: there is no mask to add one to.
/// New mask puts the sections back at their top: the new mask's
/// name and shapes are in the first section, and the button is in
/// reach from any scroll since the list is pinned.
#[test]
fn new_mask_brings_the_sections_back_to_their_top() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.set_panel_scroll(-900.0);
    let (at, size) = crate::testing::by_id(&app, "AdjustmentsList::new-mask-button");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 2);
    assert_eq!(app.get_panel_scroll(), 0.0, "the sections are at their top");
}

/// An object mask made, its pick placed, and the tool put down, with
/// the panel scrolled to its foot at each step: the panel never
/// scrolls past what its sections reach, so no room is left empty
/// under them while the MASK and WHITE BALANCE sections sit out of
/// reach above (issue 157). The wheel then takes it back to the
/// MASK section's top. At two window sizes, with one mask and with
/// several.
#[test]
fn an_object_mask_never_leaves_the_panel_scrolled_past_its_end() {
    use crate::testing::{assert_panel_in_range, panel_to_end, settle};
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::WindowEvent;
    for (w, h) in [(1683.0, 1000.0), (1500.0, 800.0)] {
        for masks in [1, 3] {
            let app = window(1);
            app.window().set_size(slint::LogicalSize::new(w, h));
            let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
            app.set_panel_tab("Masks".into());
            for (_, _, set) in crate::panel::edit::FOLDS {
                set(&app, false);
            }
            for _ in 1..masks {
                app.invoke_new_mask();
            }
            let at = format!("{w}x{h}, {masks} masks");
            app.invoke_new_mask();
            settle(&app);
            panel_to_end(&app);
            app.invoke_add_shape("Object".into(), "Add".into());
            assert_panel_in_range(&app, &format!("{at}: Object in hand"));
            panel_to_end(&app);
            app.invoke_place_pressed(300.0, 200.0, false);
            app.invoke_place_released();
            assert_panel_in_range(&app, &format!("{at}: picked"));
            panel_to_end(&app);
            app.invoke_stop_placing();
            assert_panel_in_range(&app, &format!("{at}: put down"));
            // The tester's view: the sections below MASK folded
            // after the panel was at its foot.
            panel_to_end(&app);
            for (_, _, set) in crate::panel::edit::FOLDS {
                set(&app, true);
            }
            app.set_collapsed_light(false);
            assert_panel_in_range(&app, &format!("{at}: folded"));
            // The wheel up over the view reaches the MASK section.
            let view = ElementHandle::find_by_element_id(&app, "App::panel-view")
                .next()
                .expect("the panel's view");
            let (top, size) = (view.absolute_position(), view.size());
            for _ in 0..60 {
                app.window().dispatch_event(WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(
                        top.x + size.width / 2.0,
                        top.y + size.height / 2.0,
                    ),
                    delta_x: 0.0,
                    delta_y: 120.0,
                });
            }
            settle(&app);
            assert_eq!(
                app.get_panel_scroll(),
                0.0,
                "{at}: the wheel took it to the top"
            );
            let mask = ElementHandle::find_by_element_id(&app, "App::mask-section")
                .next()
                .expect("the MASK section");
            let view = ElementHandle::find_by_element_id(&app, "App::panel-view")
                .next()
                .expect("the panel's view");
            let top = view.absolute_position().y;
            assert!(
                mask.absolute_position().y >= top - 0.5,
                "{at}: the MASK section's top at {}, the view's {}",
                mask.absolute_position().y,
                top
            );
        }
    }
}

/// New mask hands the new mask's name the keys, its placeholder
/// selected: a name typed at once replaces it, and none of its
/// letters reaches the window's keys. Enter gives them back. A
/// second mask, made with the section already up, does the same.
#[test]
fn a_new_masks_name_takes_the_keys() {
    use crate::testing::{press, settle, type_text};
    use slint::platform::Key;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.set_collapsed_mask(true);
    for (mask, name) in [(1, "Sky"), (2, "Face")] {
        let (at, size) = crate::testing::by_id(&app, "AdjustmentsList::new-mask-button");
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(&app);
        assert_eq!(app.get_target(), mask);
        assert!(!app.get_collapsed_mask(), "the name's section opens");
        type_text(&app, name);
        assert_eq!(app.get_adjustment_name(), name);
        assert_eq!(
            app.get_adjustment_names().row_data(mask as usize).unwrap(),
            name
        );
        assert!(!app.get_proofing(), "S went to the name, not to the proof");
        press(&app, Key::Return);
        settle(&app);
    }
    press(&app, "g");
    assert!(app.get_grid_open(), "Enter gave the keys back");
}

#[test]
fn new_mask_is_there_with_nothing_chosen_and_no_shape_button_yet() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    assert_eq!(
        crate::testing::count_id(&app, "AdjustmentsList::new-mask-button"),
        1
    );
    assert_eq!(
        crate::testing::count_id(&app, "AdjustmentsSection::shape-subject"),
        0
    );
    assert_eq!(
        crate::testing::count_id(&app, "AdjustmentsSection::shape-background"),
        0
    );
}

/// The Masks tab's own read of the roadmap line this redesign is
/// for: the shape buttons (Background beside Subject) sit once,
/// under the chosen mask's "Add a shape", and "New mask" is the
/// only other way to start one — never the two ways to reach the
/// same button that used to double Subject, Sky and the rest.
#[test]
fn the_shape_buttons_and_new_mask_each_appear_once() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1000.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    // Queried only after the mask exists: a query on this window
    // before its "if" turns true leaves every later one, even of
    // a control already there, finding nothing (a quirk of the
    // testing backend's element cache, not of the layout).
    app.invoke_new_mask();
    assert_eq!(
        crate::testing::count_id(&app, "AdjustmentsList::new-mask-button"),
        1,
        "New mask once"
    );
    settle_layout(&app);
    let bounds = |id: &str| {
        let e = ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("{id}"));
        (e.absolute_position().y, e.size().height)
    };
    // The panel scrolled as a wheel would, until the MASK
    // section's foot, where the shape buttons are, is in view:
    // the buttons are counted whatever the section's height.
    let (view_top, view_height) = bounds("App::panel-view");
    let (section_top, section_height) = bounds("App::mask-section");
    let over = section_top + section_height - (view_top + view_height);
    if over > 0.0 {
        app.set_panel_scroll(app.get_panel_scroll() - over);
        settle_layout(&app);
    }
    // Counted over the whole window, by what they are: panel
    // buttons carrying the word, in the window's language, so a
    // second way to the same shape anywhere (the list, a menu) is
    // caught, and the mixer's Luminance slider is not one.
    let buttons = |msgid: &str| {
        let label = slint::SharedString::from(crate::i18n::text(msgid));
        ElementHandle::find_by_element_type_name(&app, "PanelButton")
            .filter(|b| {
                let label = label.clone();
                b.query_descendants()
                    .match_predicate(move |e| e.accessible_label().as_ref() == Some(&label))
                    .find_first()
                    .is_some()
            })
            .count()
    };
    for label in [
        "Linear",
        "Radial",
        "Brush",
        "Subject",
        "Background",
        "Sky",
        "Object",
        "Luminance",
        "Color",
    ] {
        assert_eq!(buttons(label), 1, "{label} should appear once");
    }
}

/// The Add/Subtract/Intersect row only makes sense once the mask
/// already has a shape to join, take from or intersect with — a
/// first shape is always Add, whatever it says. A mask "New mask"
/// just made, with none yet, does not show it; one with a shape
/// does.
#[test]
fn the_mode_row_is_hidden_until_the_mask_has_a_shape() {
    let empty = window(1);
    // The tall desktop window the test was written at.
    empty.window().set_size(slint::LogicalSize::new(
        1500.0,
        950.0 + crate::testing::STRIP_BAR,
    ));
    let (_state, _worker) = crate::testing::state_for(&empty, Vec::new());
    empty.set_panel_tab("Masks".into());
    empty.invoke_new_mask();
    assert_eq!(
        crate::testing::count_id(&empty, "AdjustmentsSection::shape-mode-row"),
        0
    );

    let with_shape = window(1);
    // The tall desktop window the test was written at.
    with_shape.window().set_size(slint::LogicalSize::new(
        1500.0,
        950.0 + crate::testing::STRIP_BAR,
    ));
    let (_state, _worker) = crate::testing::state_for(&with_shape, Vec::new());
    with_shape.set_panel_tab("Masks".into());
    with_shape.invoke_new_mask();
    with_shape.invoke_add_shape("Subject".into(), "Add".into());
    assert_eq!(
        crate::testing::count_id(&with_shape, "AdjustmentsSection::shape-mode-row"),
        1
    );
}

/// A window with one adjustment whose only shape is `shape`, chosen
/// as the render step would leave it, over a 400 by 300 source at
/// zoom one; and the viewport's top left in the window, so a test
/// can press where `source_to_view` puts a point of the shape.
fn body_setup(
    shape: Shape,
) -> (
    App,
    Rc<Shared>,
    Rc<crate::worker::Worker>,
    slint::LogicalPosition,
) {
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
        st.develop.edit.adjustments.push(Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: shape.clone(),
                    ..Default::default()
                }],
                invert: false,
                ..Default::default()
            },
            ..Default::default()
        });
        st.develop.target = Some(0);
    }
    // The state's own models on the view, as the window's start puts
    // them there.
    app.set_mask_handles(ModelRc::from(state.borrow().develop.mask_handles.clone()));
    app.set_mask_line_angles(ModelRc::from(
        state.borrow().develop.mask_line_angles.clone(),
    ));
    app.set_panel_tab("Masks".into());
    app.set_component(0);
    app.set_mask_kind(shape.name().into());
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    (app, state, worker, base)
}

/// Where in the window a point of the masks' units is shown.
fn shown_at(
    app: &App,
    state: &Rc<Shared>,
    base: slint::LogicalPosition,
    u: f32,
    v: f32,
) -> (f32, f32) {
    let (x, y) = source_to_view(&state.borrow(), app, u, v);
    (base.x + x, base.y + y)
}

fn the_shape(state: &Rc<Shared>) -> Shape {
    state.borrow().develop.edit.adjustments[0].mask.components[0]
        .shape
        .clone()
}

fn a_radial(rx: f32, ry: f32) -> Shape {
    Shape::Radial {
        center: [0.5, 0.375],
        radius: [rx, ry],
        angle: 0.0,
        feather: 0.5,
    }
}

/// The tester's report: a drag anywhere inside a radial's ellipse,
/// not only on its center handle, moves the radial; the picture
/// stays where it was.
#[test]
fn a_drag_inside_a_radial_moves_it_rather_than_the_picture() {
    let (app, state, _worker, base) = body_setup(a_radial(0.2, 0.1));
    // Halfway out along the long axis, well clear of every handle.
    let press = shown_at(&app, &state, base, 0.6, 0.375);
    let was_center = state.borrow().develop.center;
    let (center_x, center_y) = shown_at(&app, &state, base, 0.5, 0.375);
    crate::testing::drag(
        &app,
        &[
            press,
            (press.0 + 10.0, press.1),
            (press.0 + 40.0, press.1 + 20.0),
        ],
    );
    let want = view_to_source(
        &state.borrow(),
        &app,
        center_x - base.x + 40.0,
        center_y - base.y + 20.0,
    );
    let Shape::Radial { center, radius, .. } = the_shape(&state) else {
        panic!("still a radial");
    };
    assert!(
        (center[0] - want.0).abs() < 1e-4 && (center[1] - want.1).abs() < 1e-4,
        "{center:?} vs {want:?}"
    );
    assert!(center[0] > 0.55, "{center:?} did not move");
    assert_eq!(radius, [0.2, 0.1], "a move is not a resize");
    assert!(
        !app.get_mask_body_moving(),
        "the move cursor outlived the release"
    );
    assert_eq!(
        state.borrow().develop.center,
        was_center,
        "the picture panned"
    );
    assert!(
        state.borrow().develop.mask_drag.is_none(),
        "the drag was let go"
    );
}

/// A linear's body is the band between its lines, the whole width
/// of the picture: a drag there far from its handles moves both.
#[test]
fn a_drag_on_a_linears_band_moves_the_gradient() {
    let linear = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    let (app, state, _worker, base) = body_setup(linear);
    let press = shown_at(&app, &state, base, 0.15, 0.375);
    let was_center = state.borrow().develop.center;
    crate::testing::drag(
        &app,
        &[press, (press.0, press.1 + 10.0), (press.0, press.1 + 40.0)],
    );
    let Shape::Linear { from, to, .. } = the_shape(&state) else {
        panic!("still a linear");
    };
    // Forty view pixels at zoom one on a 400 wide source.
    let dv = 40.0 * app.window().scale_factor() / 400.0;
    assert!((from[0] - 0.5).abs() < 1e-4 && (to[0] - 0.5).abs() < 1e-4);
    assert!((from[1] - (0.3 + dv)).abs() < 1e-4, "{from:?}");
    assert!((to[1] - (0.45 + dv)).abs() < 1e-4, "{to:?}");
    assert!(!app.get_mask_body_moving(), "the move outlived the release");
    assert_eq!(
        state.borrow().develop.center,
        was_center,
        "the picture panned"
    );
}

/// The wheel at `at` in the window, `delta` of it, with Shift held or
/// not.
fn wheel(app: &App, at: (f32, f32), delta: (f32, f32), shift: bool) {
    use slint::platform::{Key, WindowEvent};
    let text: slint::SharedString = Key::Shift.into();
    if shift {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    }
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(at.0, at.1),
        delta_x: delta.0,
        delta_y: delta.1,
    });
    if shift {
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
}

/// The wheel over a linear's middle handle and its Curvature slider are
/// one value, read into the mask: a click a step, Shift's a finer one
/// (sideways too, as a Mac sends it), a touchpad's small deltas added
/// up, held at the ends. Over an end handle the wheel is the picture's,
/// and choosing the shape again shows its curvature on the slider.
#[test]
fn the_wheel_on_a_linears_middle_handle_bends_it_with_the_slider() {
    let linear = Shape::Linear {
        from: [0.5, 0.2],
        to: [0.5, 0.55],
        curvature: 0.0,
    };
    let (app, state, _worker, base) = body_setup(linear);
    {
        let st = state.borrow();
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
        show_shape(&st, &app, &st.develop.edit);
    }
    let read = || {
        let st = state.borrow();
        let edit = read_edit(&app, &st.develop.edit, st.develop.target);
        let Shape::Linear { curvature, .. } = edit.adjustments[0].mask.components[0].shape else {
            panic!("still a linear");
        };
        assert_eq!(curvature, app.get_mask_curvature(), "the slider's value");
        curvature
    };
    let near = |want: f32| {
        let got = read();
        assert!((got - want).abs() < 1e-5, "{got} for {want}");
    };
    assert_eq!(app.get_component_kind(), "Linear");
    assert_eq!(read(), 0.0);
    let middle = shown_at(&app, &state, base, 0.5, 0.375);
    wheel(&app, middle, (0.0, 60.0), false);
    near(0.1);
    assert_eq!(state.borrow().develop.zoom, 1.0, "and not a zoom too");
    wheel(&app, middle, (0.0, 60.0), true);
    near(0.12);
    wheel(&app, middle, (60.0, 0.0), true);
    near(0.14);
    // With Alt held too, which steps the frames over the picture.
    let steps = Rc::new(Cell::new(0));
    let counted = steps.clone();
    app.on_step(move |by, _| counted.set(counted.get() + by));
    let alt: slint::SharedString = slint::platform::Key::Alt.into();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: alt.clone() });
    wheel(&app, middle, (0.0, 60.0), false);
    near(0.24);
    wheel(&app, middle, (0.0, -60.0), false);
    near(0.14);
    assert_eq!(steps.get(), 0, "Alt over the handle steps no frame");
    let beside = shown_at(&app, &state, base, 0.25, 0.7);
    wheel(&app, beside, (0.0, -60.0), false);
    assert_eq!(steps.get(), 1, "and beside it does");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: alt });
    near(0.14);
    wheel(&app, middle, (0.0, -15.0), false);
    wheel(&app, middle, (0.0, -15.0), false);
    near(0.14);
    wheel(&app, middle, (0.0, -15.0), false);
    near(0.04);
    // As many steps back as out end at zero itself: straight.
    wheel(&app, middle, (0.0, -60.0), true);
    wheel(&app, middle, (0.0, -60.0), true);
    for way in [60.0, -60.0] {
        for _ in 0..7 {
            wheel(&app, middle, (0.0, way), false);
        }
    }
    assert_eq!(read(), 0.0, "not a hair off it");
    for _ in 0..30 {
        wheel(&app, middle, (0.0, -60.0), false);
    }
    near(-greycard_edit::mask::MAX_CURVATURE);
    let end = shown_at(&app, &state, base, 0.5, 0.2);
    wheel(&app, end, (0.0, 60.0), false);
    near(-greycard_edit::mask::MAX_CURVATURE);
    assert!(
        state.borrow().develop.zoom > 1.0,
        "an end handle's wheel is the picture's"
    );
    // The slider's side of it, and the shape shown again from the edit.
    app.set_mask_curvature(0.6);
    app.invoke_view_changed();
    near(0.6);
    let mut edit = {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    app.set_mask_curvature(0.0);
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_mask_curvature(), 0.6, "shown from the mask");
    edit.adjustments[0].mask.components[0].shape = a_radial(0.2, 0.1);
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_mask_curvature(), 0.0, "another shape has none");
}

/// A slider let go where it shows 0, a hair off it, makes a straight
/// gradient, not one curved by nothing anybody sees; a value that small
/// in a file is no edit by being looked at.
#[test]
fn a_curvature_moved_to_where_it_shows_zero_is_zero() {
    let bent = |curvature: f32| Shape::Linear {
        from: [0.5, 0.2],
        to: [0.5, 0.55],
        curvature,
    };
    let (app, state, _worker, _base) = body_setup(bent(0.5));
    let shown = |curvature: f32| {
        state.borrow_mut().develop.edit.adjustments[0]
            .mask
            .components[0]
            .shape = bent(curvature);
        let st = state.borrow();
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    };
    let read = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target).adjustments[0]
            .mask
            .components[0]
            .shape
            .clone()
    };
    shown(0.5);
    for (moved, want) in [(-1.2e-7, 0.0), (0.009, 0.0), (0.02, 0.02), (-0.02, -0.02)] {
        app.set_mask_curvature(moved);
        assert_eq!(read(), bent(want), "moved to {moved}");
        assert_eq!(read().is_curved(), want != 0.0);
    }
    shown(0.005);
    assert_eq!(read(), bent(0.005), "as the file has it");
}

/// A curved linear's guide is three curves where the mask is level, on
/// the view, through its handles; a straight one's is its lines as
/// ever, with no curve.
#[test]
fn a_curved_linears_guide_is_three_curves_through_its_handles() {
    let shape = |curvature: f32| Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature,
    };
    let (app, state, _worker, _base) = body_setup(shape(0.0));
    app.set_mask_line_curves(ModelRc::from(
        state.borrow().develop.mask_line_curves.clone(),
    ));
    let show = |curvature: f32| {
        state.borrow_mut().develop.edit.adjustments[0]
            .mask
            .components[0]
            .shape = shape(curvature);
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
        app.get_mask_line_curves().iter().collect::<Vec<_>>()
    };
    assert!(show(0.0).is_empty(), "straight");
    for case in GEOMETRIES {
        set_geometry(&app, &state, case);
        for curvature in [0.4, -2.0] {
            let curves = show(curvature);
            assert_eq!(curves.len(), 3, "{case:?}");
            let bent = shape(curvature);
            for (curve, want) in curves.iter().zip([0.5, 1.0, 0.0]) {
                // Every end of a stretch, back from the view.
                let ends: Vec<(f32, f32)> = curve
                    .split(['M', 'Q'])
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| {
                        let n: Vec<f32> =
                            s.split_whitespace().map(|n| n.parse().unwrap()).collect();
                        (n[n.len() - 2], n[n.len() - 1])
                    })
                    .collect();
                assert!(ends.len() > 8, "{case:?}: {curve}");
                for (x, y) in ends {
                    let (u, v) = view_to_source(&state.borrow(), &app, x, y);
                    let got = bent.at(u, v, 0.75);
                    assert!((got - want).abs() < 0.02, "{case:?}: {got} for {want}");
                }
            }
        }
    }
    assert!(show(0.0).is_empty(), "straight again");
}

/// The angle on the view, degrees modulo a half turn, from `a` to `b`.
fn view_angle(a: (f32, f32), b: (f32, f32)) -> f32 {
    (b.1 - a.1).atan2(b.0 - a.0).to_degrees().rem_euclid(180.0)
}

/// How far apart two angles modulo a half turn are, degrees.
fn apart(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(180.0);
    d.min(180.0 - d)
}

/// Sets the picture's geometry and zoom as `case` has them: (turns,
/// flip, straighten, vertical, horizontal, zoom).
fn set_geometry(app: &App, state: &Rc<Shared>, case: (i32, bool, f32, f32, f32, f32)) {
    let (turns, flip, straighten, vertical, horizontal, zoom) = case;
    app.set_geo_turns(turns);
    app.set_geo_flip(flip);
    app.set_geo_angle(straighten);
    app.set_geo_vertical(vertical);
    app.set_geo_horizontal(horizontal);
    state.borrow_mut().develop.zoom = zoom;
}

/// The shape chosen and shown, then each line drawn checked against
/// where the shape is level through its handle on the view: the
/// picture of a short step square to the gradient, in the source.
/// Returns the angles drawn.
fn lines_drawn_level(app: &App, state: &Rc<Shared>, shape: &Shape, case: &str) -> Vec<f32> {
    state.borrow_mut().develop.edit.adjustments[0]
        .mask
        .components[0]
        .shape = shape.clone();
    show_shape(&state.borrow(), app, &state.borrow().develop.edit);
    let Shape::Linear { from, to, .. } = *shape else {
        unreachable!()
    };
    let map = ViewMap::of(&state.borrow(), app);
    let (ax, ay) = (to[0] - from[0], to[1] - from[1]);
    let len = ax.hypot(ay);
    let n = (-ay / len * 1e-3, ax / len * 1e-3);
    let drawn = app.get_mask_line_angles();
    assert_eq!(drawn.row_count(), 3, "{case}");
    let mut out = Vec::new();
    // The three handles a line goes through. The fourth, the turn
    // handle, has none.
    for (i, h) in shape.handles().iter().take(3).enumerate() {
        let level = view_angle(map.to_view(h.0, h.1), map.to_view(h.0 + n.0, h.1 + n.1));
        let line = drawn.row_data(i).unwrap();
        assert!(
            apart(line, level) < 0.05,
            "{case}: line {i} drawn at {line}, the shape level at {level}"
        );
        out.push(line);
    }
    out
}

/// The red, half at `mid`, is half straight up and down it on the
/// view.
fn half_upright_through(app: &App, state: &Rc<Shared>, shape: &Shape, mid: (f32, f32), case: &str) {
    let (mx, my) = source_to_view(&state.borrow(), app, mid.0, mid.1);
    for dy in [-80.0, -30.0, 30.0, 80.0] {
        let (u, v) = view_to_source(&state.borrow(), app, mx, my + dy);
        let value = shape.at(u, v, 1.0);
        assert!(
            (value - 0.5).abs() < 2e-3,
            "{case}: {value} at {dy} view pixels from the middle"
        );
    }
}

/// The point `reach` from `at`, in the masks' units, square there to
/// the line the view shows in direction `line`: the far end of a
/// gradient from `at` whose line through `at` runs so on the view.
fn square_to(st: &State, app: &App, at: (f32, f32), line: (f32, f32), reach: f32) -> (f32, f32) {
    let (lx, ly) = ViewMap::of(st, app)
        .direction_in_source(at, line)
        .expect("the map does not fold");
    let len = lx.hypot(ly);
    (at.0 + ly / len * reach, at.1 - lx / len * reach)
}

/// The geometries the linear's lines are checked under, (turns, flip,
/// straighten, vertical, horizontal, zoom): the keystones are the cases
/// that were off; the rest keep right angles and agreed before.
const GEOMETRIES: [(i32, bool, f32, f32, f32, f32); 7] = [
    (0, false, 0.0, 20.0, 0.0, 1.0),
    (0, false, 0.0, 0.0, -15.0, 1.0),
    (1, true, 7.0, -12.0, 9.0, 2.5),
    (0, false, 0.0, 0.0, 0.0, 1.0),
    (1, false, 0.0, 0.0, 0.0, 1.0),
    (3, true, 0.0, 0.0, 0.0, 1.0),
    (0, false, -8.0, 0.0, 0.0, 3.0),
];

/// Issue 291: a linear held to its angle steps over a keystoned
/// picture, its lines upright on the view, put its red off them. The
/// shape's value is level along lines square to it in the source, which
/// a keystone tilts on the view: the step and the lines drawn have to
/// be the view's picture of those, not lines square on the view.
#[test]
fn a_linear_on_a_keystoned_picture_shows_its_lines_where_it_acts() {
    let linear = Shape::Linear {
        from: [0.2, 0.3],
        to: [0.3, 0.3],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    for g in GEOMETRIES {
        let case = format!("{g:?}");
        set_geometry(&app, &state, g);
        // Shift's step on an end turning about the middle, off the
        // picture's center, of a gradient whose middle line is three
        // degrees off upright on the view: it is to be upright.
        let mid = (0.25, 0.4);
        let p = {
            let st = state.borrow();
            let p = square_to(&st, &app, mid, (-0.05, 1.0), 0.06);
            on_view_step(&st, &app, mid, p, true)
        };
        let held = Shape::Linear {
            from: [2.0 * mid.0 - p.0, 2.0 * mid.1 - p.1],
            to: [p.0, p.1],
            curvature: 0.0,
        };
        half_upright_through(&app, &state, &held, mid, &case);
        let drawn = lines_drawn_level(&app, &state, &held, &case);
        assert!(
            apart(drawn[0], 90.0) < 0.05,
            "{case}: the middle line upright, as Shift held it"
        );
    }
    // The review's probe: a strong keystone and a gradient whose far
    // line, a full length along, is past the horizon.
    set_geometry(&app, &state, (0, false, 0.0, 40.0, 0.0, 1.0));
    for far in [0.3, 0.1, -0.2] {
        let shape = Shape::Linear {
            from: [0.6, 0.1],
            to: [far, 0.1],
            curvature: 0.0,
        };
        lines_drawn_level(&app, &state, &shape, &format!("40 degrees, to {far}"));
    }
}

/// Shift holds one line of a linear to the step, placing it and
/// dragging its ends alike: its middle. A gradient placed with Shift
/// over a keystone keeps its angle when an end is then dragged with
/// Shift, about the middle or, with Alt, about the far end.
#[test]
fn shift_holds_a_linears_middle_line_placing_and_dragging_alike() {
    let linear = Shape::Linear {
        from: [0.2, 0.3],
        to: [0.3, 0.3],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    for g in GEOMETRIES {
        let case = format!("{g:?}");
        set_geometry(&app, &state, g);
        // Placed: pressed at `from`, let go where its lines are a
        // little off upright on the view.
        let from = (0.15, 0.45);
        let to = {
            let st = state.borrow();
            let at = square_to(&st, &app, from, (-0.02, 1.0), 0.2);
            on_view_step(&st, &app, from, at, false)
        };
        let placed = Shape::Linear {
            from: [from.0, from.1],
            to: [to.0, to.1],
            curvature: 0.0,
        };
        let mid = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
        half_upright_through(&app, &state, &placed, mid, &format!("{case} placed"));
        // Its end taken with Shift where it already is, about the
        // middle and, with Alt, about the far end: nothing turns.
        for alt in [false, true] {
            let dragged = placed.dragged_held(2, to, alt, |a, q| {
                on_view_step(&state.borrow(), &app, a, q, !alt)
            });
            let Shape::Linear { from: f, to: t, .. } = dragged else {
                unreachable!()
            };
            assert!(
                (t[0] - to.0).abs() < 1e-4
                    && (t[1] - to.1).abs() < 1e-4
                    && (f[0] - from.0).abs() < 1e-4
                    && (f[1] - from.1).abs() < 1e-4,
                "{case} alt {alt}: {f:?} {t:?} from {from:?} {to:?}"
            );
        }
    }
}

/// With no keystone Shift's step is what it always was: the end turned
/// on the view about the point that stays, at the pointer's distance
/// there, placing and dragging alike.
#[test]
fn shift_on_a_flat_picture_steps_as_it_always_has() {
    let linear = Shape::Linear {
        from: [0.2, 0.3],
        to: [0.3, 0.3],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    for g in GEOMETRIES.into_iter().filter(|g| g.3 == 0.0 && g.4 == 0.0) {
        set_geometry(&app, &state, g);
        let st = state.borrow();
        let map = ViewMap::of(&st, &app);
        for (fixed, p) in [
            ((0.25, 0.4), (0.4, 0.43)),
            ((0.15, 0.45), (0.2, 0.2)),
            ((0.6, 0.3), (0.35, 0.36)),
        ] {
            for about_middle in [true, false] {
                let a = map.to_view(fixed.0, fixed.1);
                let s = on_angle_step(a, map.to_view(p.0, p.1));
                let got = on_view_step(&st, &app, fixed, p, about_middle);
                let got = map.to_view(got.0, got.1);
                assert!(
                    (got.0 - s.0).hypot(got.1 - s.1) < 5e-3,
                    "{g:?} {fixed:?} {p:?} {about_middle}: {got:?} vs {s:?}"
                );
            }
        }
    }
}

/// The review's draw: under a strong keystone a small step on the view
/// is a large turn in the source, and the end put at the pointer's
/// distance in the source ran off the screen. It keeps the pointer's
/// distance on the view, so it lands near the pointer.
#[test]
fn shift_on_a_strong_keystone_keeps_the_end_near_the_pointer() {
    let linear = Shape::Linear {
        from: [0.2, 0.3],
        to: [0.3, 0.3],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    let draws = [
        (
            (0, false, 0.0, 40.0, -40.0, 1.0),
            (0.2125, 0.2231),
            (0.2770, 0.1643),
        ),
        ((0, false, 0.0, 30.0, 30.0, 1.0), (0.3, 0.2), (0.7, 0.5)),
        ((0, false, 0.0, 30.0, 30.0, 1.0), (0.8, 0.6), (0.2, 0.1)),
        ((0, false, 0.0, 20.0, 0.0, 1.0), (0.1, 0.6), (0.5, 0.35)),
    ];
    for (g, fixed, p) in draws {
        set_geometry(&app, &state, g);
        let st = state.borrow();
        let map = ViewMap::of(&st, &app);
        let a = map.to_view(fixed.0, fixed.1);
        let pv = map.to_view(p.0, p.1);
        let reach = (pv.0 - a.0).hypot(pv.1 - a.1);
        for about_middle in [true, false] {
            let q = on_view_step(&st, &app, fixed, p, about_middle);
            let qv = map.to_view(q.0, q.1);
            let off = (qv.0 - pv.0).hypot(qv.1 - pv.1);
            assert!(
                qv.0.is_finite() && qv.1.is_finite() && off <= reach,
                "{g:?} {about_middle}: the end at {qv:?}, {off} from the pointer at {pv:?}, \
                 {reach} from the fixed point"
            );
            // On the pointer's side of the fixed point.
            assert!(
                (qv.0 - a.0) * (pv.0 - a.0) + (qv.1 - a.1) * (pv.1 - a.1) > 0.0,
                "{g:?} {about_middle}: {qv:?} turned back from {pv:?}"
            );
        }
    }
}

/// A radial's outline runs through its four handles under a stretch
/// and a shear, which leave its radii off square on the view: the
/// ellipse drawn is the one the two are conjugate radii of. Turned
/// only, the radii are its axes as they were.
#[test]
fn a_radials_outline_runs_through_its_handles_under_a_stretch_and_a_shear() {
    let radial = Shape::Radial {
        center: [0.5, 0.375],
        radius: [0.2, 0.08],
        angle: 25.0,
        feather: 0.5,
    };
    let (app, state, _worker, _base) = body_setup(radial);
    for (turn, stretch, shear) in [
        (0.0f32, 0.0f32, 0.0f32),
        (7.0, 35.0, 0.0),
        (-4.0, -20.0, 12.0),
    ] {
        app.set_geo_angle(turn);
        app.set_geo_stretch(stretch);
        app.set_geo_shear(shear);
        show_shape(&state.borrow(), &app, &state.borrow().develop.edit);
        // The center and the four axis ends: the handles after them,
        // on the feather's ring and past the ends, are off the outline.
        let handles: Vec<Pt> = app.get_mask_handles().iter().take(5).collect();
        assert_eq!(handles.len(), 5);
        let (rx, ry) = (app.get_mask_rx(), app.get_mask_ry());
        let (s, c) = app.get_mask_angle().to_radians().sin_cos();
        for h in &handles[1..] {
            let (dx, dy) = (h.x - handles[0].x, h.y - handles[0].y);
            let (along, across) = (dx * c + dy * s, dy * c - dx * s);
            let on = (along / rx).powi(2) + (across / ry).powi(2);
            assert!(
                (on - 1.0).abs() < 2e-3,
                "{turn} {stretch} {shear}: a handle {on} off the outline"
            );
        }
        // The first half axis is the one along the first radius.
        let first = (handles[1].x - handles[0].x).hypot(handles[1].y - handles[0].y);
        let second = (handles[3].x - handles[0].x).hypot(handles[3].y - handles[0].y);
        assert_eq!(rx > ry, first > second, "{turn} {stretch} {shear}");
    }
}

/// A linear of no length draws its lines upright, as it always has.
#[test]
fn a_linear_of_no_length_draws_its_lines_upright() {
    let linear = Shape::Linear {
        from: [0.4, 0.3],
        to: [0.4, 0.3],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    show_shape(&state.borrow(), &app, &state.borrow().develop.edit);
    let drawn = app.get_mask_line_angles();
    assert_eq!(drawn.row_count(), 3);
    for i in 0..3 {
        assert_eq!(drawn.row_data(i), Some(90.0));
    }
    assert_eq!(app.get_mask_angle(), 90.0);
}

/// The linear's lines are shown at every frame drawn: with nothing
/// changed, the view keeps the one model it was given and its rows as
/// they were, so a chosen linear asks for no frame of its own.
#[test]
fn a_linears_lines_shown_again_unchanged_keep_their_model() {
    let linear = Shape::Linear {
        from: [0.2, 0.3],
        to: [0.3, 0.35],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    app.set_geo_vertical(15.0);
    show_shape(&state.borrow(), &app, &state.borrow().develop.edit);
    let model = app.get_mask_line_angles();
    let kept = ModelRc::from(state.borrow().develop.mask_line_angles.clone());
    assert!(model == kept, "the view holds the state's own model");
    let rows: Vec<f32> = model.iter().collect();
    assert_eq!(rows.len(), 3);
    show_shape(&state.borrow(), &app, &state.borrow().develop.edit);
    assert!(app.get_mask_line_angles() == model, "the same model");
    assert_eq!(model.iter().collect::<Vec<f32>>(), rows);
}

/// The brush's ring, and the repair tool's after it, shows under
/// the pointer with Shift held at rest, where Shift and a bracket
/// set the feather it draws, and goes only while a drag under
/// Shift pans the picture.
#[test]
fn a_tools_ring_stays_under_shift_until_a_drag_pans() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (3000, 2000);
        st.develop.center = (1500.0, 1000.0);
    }
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    rest();
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    let rings =
        || i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Ring").count();
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let at = |x: f32| slint::LogicalPosition::new(base.x + x, base.y + 300.0);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(400.0),
    });
    assert!(rings() > 0, "the ring under the pointer");
    let shift = |down: bool| {
        let text = Key::Shift.into();
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    shift(true);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(410.0),
    });
    assert!(rings() > 0, "Shift at rest keeps the ring");
    let was = state.borrow().develop.center;
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(410.0),
        button: PointerEventButton::Left,
    });
    for x in [430.0, 460.0] {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
    }
    assert_ne!(state.borrow().develop.center, was, "Shift's drag pans");
    assert_eq!(rings(), 0, "a drag that pans takes it away");
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(460.0),
        button: PointerEventButton::Left,
    });
    assert!(rings() > 0, "back once the pan ends");
    shift(false);
    assert!(rings() > 0);

    // The repair tool's ring likewise.
    crate::testing::press(&app, slint::platform::Key::Escape);
    app.invoke_retouch_toggled("Heal".into());
    assert_eq!(app.get_retouch_mode(), "Heal");
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(400.0),
    });
    assert!(rings() > 0, "the patch's ring");
    shift(true);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(410.0),
    });
    assert!(rings() > 0, "Shift at rest keeps it");
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(410.0),
        button: PointerEventButton::Left,
    });
    for x in [430.0, 460.0] {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
    }
    assert_eq!(rings(), 0, "a drag that pans takes it away");
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(460.0),
        button: PointerEventButton::Left,
    });
    shift(false);
    assert!(rings() > 0, "back once the pan ends");
}

/// Shift taken mid-drag holds a radial to a circle from the next
/// move, and let go mid-drag lets it go, on a placed radial's
/// handle and on a radial being placed alike.
#[test]
fn shift_taken_or_let_go_mid_drag_acts_on_the_next_move() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    let shift = |app: &App, down: bool| {
        let text = Key::Shift.into();
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    let to = |app: &App, p: (f32, f32)| {
        let position = slint::LogicalPosition::new(p.0, p.1);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
    };
    let button = |app: &App, p: (f32, f32), down: bool| {
        let position = slint::LogicalPosition::new(p.0, p.1);
        let button = PointerEventButton::Left;
        app.window().dispatch_event(if down {
            WindowEvent::PointerPressed { position, button }
        } else {
            WindowEvent::PointerReleased { position, button }
        });
    };
    let radii = |s: &Shape| {
        let Shape::Radial { radius, .. } = *s else {
            panic!("{s:?}")
        };
        radius
    };

    // A placed radial's long axis end.
    let radial = a_radial(0.2, 0.1);
    let (app, state, _worker, base) = body_setup(radial.clone());
    let pts: Vec<Pt> = radial
        .handles()
        .into_iter()
        .map(|(u, v)| {
            let (x, y) = source_to_view(&state.borrow(), &app, u, v);
            Pt { x, y }
        })
        .collect();
    app.set_mask_handles(ModelRc::new(VecModel::from(pts)));
    let (u, v) = radial.handles()[1];
    let at = shown_at(&app, &state, base, u, v);
    to(&app, at);
    button(&app, at, true);
    to(&app, (at.0 + 10.0, at.1));
    let r = radii(&the_shape(&state));
    assert!(r[0] > 0.2 && r[1] == 0.1, "free so far: {r:?}");
    shift(&app, true);
    to(&app, (at.0 + 20.0, at.1));
    let r = radii(&the_shape(&state));
    assert_eq!(r[0], r[1], "Shift taken: a circle: {r:?}");
    shift(&app, false);
    to(&app, (at.0 + 25.0, at.1));
    let r = radii(&the_shape(&state));
    assert!(r[0] > 0.2 && r[1] == 0.1, "Shift let go: {r:?}");
    button(&app, (at.0 + 25.0, at.1), false);

    // A radial being placed.
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (3000, 2000);
        st.develop.center = (1500.0, 1000.0);
    }
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    rest();
    app.invoke_add_shape("Radial".into(), "Add".into());
    assert_eq!(app.get_placing(), "Radial");
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let at = (base.x + 400.0, base.y + 300.0);
    let placed = || {
        let st = state.borrow();
        radii(&st.develop.edit.adjustments[0].mask.components[0].shape)
    };
    to(&app, at);
    button(&app, at, true);
    to(&app, (at.0 + 60.0, at.1 + 20.0));
    let r = placed();
    assert!(r[0] != r[1], "free so far: {r:?}");
    shift(&app, true);
    to(&app, (at.0 + 70.0, at.1 + 25.0));
    let r = placed();
    assert_eq!(r[0], r[1], "Shift taken: a circle: {r:?}");
    shift(&app, false);
    to(&app, (at.0 + 80.0, at.1 + 30.0));
    let r = placed();
    assert!(r[0] != r[1], "Shift let go: {r:?}");
    button(&app, (at.0 + 80.0, at.1 + 30.0), false);
}

/// The report's shape: a shape placed free, then Shift held at the
/// press on a handle and through a real drag of it. A radial's
/// axis end makes it a circle; a linear's end puts it on a step of
/// its angle. Without Shift the same drags hold nothing.
#[test]
fn shift_on_a_placed_shapes_handle_holds_it() {
    use slint::platform::{Key, WindowEvent};
    // A drag of handle `h` of `shape` by (dx, dy) view pixels, Shift
    // held from before the press when `shift`, and the shape after.
    let run = |shape: Shape, h: usize, (dx, dy): (f32, f32), shift: bool| {
        let (app, state, _worker, base) = body_setup(shape.clone());
        let pts: Vec<Pt> = shape
            .handles()
            .into_iter()
            .map(|(u, v)| {
                let (x, y) = source_to_view(&state.borrow(), &app, u, v);
                Pt { x, y }
            })
            .collect();
        app.set_mask_handles(ModelRc::new(VecModel::from(pts)));
        let (u, v) = shape.handles()[h];
        let at = shown_at(&app, &state, base, u, v);
        let key = |down: bool| {
            let text = Key::Shift.into();
            app.window().dispatch_event(if down {
                WindowEvent::KeyPressed { text }
            } else {
                WindowEvent::KeyReleased { text }
            });
        };
        if shift {
            key(true);
        }
        crate::testing::drag(
            &app,
            &[
                at,
                (at.0 + dx / 2.0, at.1 + dy / 2.0),
                (at.0 + dx, at.1 + dy),
            ],
        );
        if shift {
            key(false);
        }
        the_shape(&state)
    };
    let radii = |s: &Shape| {
        let Shape::Radial { radius, .. } = *s else {
            panic!("{s:?}")
        };
        radius
    };
    // The right end of the long axis, out a little.
    let held = radii(&run(a_radial(0.2, 0.1), 1, (20.0, 3.0), true));
    assert_eq!(held[0], held[1], "a circle: {held:?}");
    assert!(held[0] > 0.2, "the handle reached: {held:?}");
    let free = radii(&run(a_radial(0.2, 0.1), 1, (20.0, 3.0), false));
    assert!(free[0] > 0.2 && free[1] == 0.1, "{free:?}");
    // The top end of the short axis likewise holds by its radius.
    let held = radii(&run(a_radial(0.2, 0.1), 4, (3.0, -15.0), true));
    assert_eq!(held[0], held[1], "a circle: {held:?}");

    let degrees = |s: &Shape| {
        let Shape::Linear { from, to, .. } = *s else {
            panic!("{s:?}")
        };
        (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees()
    };
    let off_step = |a: f32| {
        let r = a.rem_euclid(15.0);
        r.min(15.0 - r)
    };
    let linear = Shape::Linear {
        from: [0.4, 0.3],
        to: [0.6, 0.45],
        curvature: 0.0,
    };
    assert!(off_step(degrees(&linear)) > 1.0, "placed off a step");
    // The turn handle held steps the angle. Free, it does not.
    let held = run(linear.clone(), 3, (17.0, -6.0), true);
    assert_ne!(held, linear, "it turned");
    assert!(off_step(degrees(&held)) < 1e-3, "{held:?}");
    let free = run(linear.clone(), 3, (17.0, -2.0), false);
    assert!(off_step(degrees(&free)) > 1.0, "{free:?}");
    // An end, held or not, spreads and never turns.
    let end = run(linear.clone(), 2, (17.0, -6.0), true);
    assert!((degrees(&end) - degrees(&linear)).abs() < 1e-3, "{end:?}");
}

/// Off the body a drag still pans, and the shape stays put.
#[test]
fn a_drag_off_the_body_still_pans() {
    let radial = a_radial(0.1, 0.05);
    let (app, state, _worker, base) = body_setup(radial.clone());
    let press = shown_at(&app, &state, base, 0.1, 0.1);
    let was_center = state.borrow().develop.center;
    crate::testing::drag(
        &app,
        &[press, (press.0 + 10.0, press.1), (press.0 + 40.0, press.1)],
    );
    assert_eq!(the_shape(&state), radial);
    assert_ne!(
        state.borrow().develop.center,
        was_center,
        "the picture did not pan"
    );
    // Nor beyond a linear's lines.
    let linear = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    let (app, state, _worker, base) = body_setup(linear.clone());
    let press = shown_at(&app, &state, base, 0.15, 0.6);
    let was_center = state.borrow().develop.center;
    crate::testing::drag(
        &app,
        &[press, (press.0, press.1 + 10.0), (press.0, press.1 + 40.0)],
    );
    assert_eq!(the_shape(&state), linear);
    assert_ne!(
        state.borrow().develop.center,
        was_center,
        "the picture did not pan"
    );
}

/// A press on the body that never clears the drag threshold is a
/// click, which zooms there as anywhere else on the picture, so a
/// shape over the whole frame does not take the click-to-zoom.
#[test]
fn a_click_on_the_body_still_zooms_and_leaves_the_shape() {
    let radial = a_radial(0.2, 0.1);
    let (app, state, _worker, base) = body_setup(radial.clone());
    let zoomed = Rc::new(Cell::new(false));
    {
        let zoomed = zoomed.clone();
        app.on_toggle_zoom(move |_, _| zoomed.set(true));
    }
    let press = shown_at(&app, &state, base, 0.6, 0.375);
    click(&app, press.0, press.1);
    assert!(zoomed.get(), "the click did not zoom");
    assert_eq!(the_shape(&state), radial);
    assert!(state.borrow().develop.mask_drag.is_none());
}

/// With a dropper in hand the picture's presses are the dropper's:
/// a drag on the body does not move the shape under it.
#[test]
fn a_drag_on_the_body_with_a_dropper_in_hand_is_the_droppers() {
    let radial = a_radial(0.2, 0.1);
    let (app, state, _worker, base) = body_setup(radial.clone());
    let grabbed = Rc::new(Cell::new(false));
    {
        let grabbed = grabbed.clone();
        app.on_mask_grabbed(move |_, _| grabbed.set(true));
    }
    app.set_picking("White".into());
    let press = shown_at(&app, &state, base, 0.6, 0.375);
    crate::testing::drag(
        &app,
        &[press, (press.0 + 10.0, press.1), (press.0 + 40.0, press.1)],
    );
    assert!(!grabbed.get(), "the body took a dropper's drag");
    assert_eq!(the_shape(&state), radial);
}

/// The body is read where the picture is shown, the crop and the
/// zoom applied: zoomed in on a cropped corner, a drag on the
/// radial there moves it, and a press where the radial would sit
/// on the whole frame at zoom one is off its body and pans.
#[test]
fn the_body_is_hit_through_the_crop_and_the_zoom() {
    let radial = Shape::Radial {
        center: [0.7, 0.55],
        radius: [0.05, 0.05],
        angle: 0.0,
        feather: 0.5,
    };
    let (app, state, _worker, base) = body_setup(radial.clone());
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(0.5);
    app.set_geo_crop_y(0.5);
    app.set_geo_crop_w(0.5);
    app.set_geo_crop_h(0.5);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 2.0;
        st.develop.center = (100.0, 75.0);
        // The cropped frame, as the next frame would set it.
        st.develop.image_size = (200, 150);
    }
    // Off the radial on the cropped, zoomed view: it pans.
    let off = shown_at(&app, &state, base, 0.7, 0.45);
    assert!(!app.invoke_mask_body_at(off.0 - base.x, off.1 - base.y, 0.0));
    let was_center = state.borrow().develop.center;
    crate::testing::drag(&app, &[off, (off.0 + 10.0, off.1), (off.0 + 40.0, off.1)]);
    assert_eq!(the_shape(&state), radial);
    assert_ne!(
        state.borrow().develop.center,
        was_center,
        "the picture did not pan"
    );
    // On it: the radial moves and the picture stays.
    let press = shown_at(&app, &state, base, 0.72, 0.55);
    assert!(app.invoke_mask_body_at(press.0 - base.x, press.1 - base.y, 0.0));
    let was_center = state.borrow().develop.center;
    crate::testing::drag(
        &app,
        &[press, (press.0 + 10.0, press.1), (press.0 + 30.0, press.1)],
    );
    let Shape::Radial { center, .. } = the_shape(&state) else {
        panic!("still a radial");
    };
    // Thirty view pixels at zoom two on a 400 wide source.
    let du = 30.0 * app.window().scale_factor() / 2.0 / 400.0;
    assert!(
        (center[0] - (0.7 + du)).abs() < 1e-3 && (center[1] - 0.55).abs() < 1e-3,
        "{center:?}"
    );
    assert_eq!(
        state.borrow().develop.center,
        was_center,
        "the picture panned"
    );
}

/// The body stops at the picture's edge: a linear's band runs on
/// into the grey around the picture as drawn, but a press there is
/// off the picture, so it pans rather than taking hold.
#[test]
fn the_grey_around_the_picture_is_not_the_body() {
    let linear = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    let (app, state, _worker, base) = body_setup(linear.clone());
    state.borrow_mut().develop.zoom = 0.25;
    let on = shown_at(&app, &state, base, 0.1, 0.375);
    assert!(app.invoke_mask_body_at(on.0 - base.x, on.1 - base.y, 0.0));
    let grey = shown_at(&app, &state, base, -0.2, 0.375);
    assert!(grey.0 > base.x, "the grey is in the viewport");
    assert!(!app.invoke_mask_body_at(grey.0 - base.x, grey.1 - base.y, 0.0));
    crate::testing::drag(
        &app,
        &[grey, (grey.0, grey.1 + 10.0), (grey.0, grey.1 + 40.0)],
    );
    assert_eq!(the_shape(&state), linear);
    assert!(state.borrow().develop.mask_drag.is_none());
}

/// Let the sections' folding and any other animation run out, so
/// positions read are where the layout settles. An animation
/// starts when its property is next read, not when what it
/// follows changes: the layout is read first, then the clock run.
fn settle_layout(app: &App) {
    for _ in 0..2 {
        mask_row(app, 0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(500));
        slint::platform::update_timers_and_animations();
    }
}

/// Where each element `id` is, top first.
fn placed_id(app: &App, id: &str) -> Vec<(slint::LogicalPosition, slint::LogicalSize)> {
    use i_slint_backend_testing::ElementHandle;
    crate::testing::count_id(app, id);
    let mut found: Vec<_> = ElementHandle::find_by_element_id(app, id)
        .map(|e| (e.absolute_position(), e.size()))
        .collect();
    found.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    found
}

/// The Adjustments list is pinned above the Masks tab's sections:
/// with the sections scrolled down to the tint, the last of them, Global
/// and each mask are still in sight, where they were before the
/// scroll and above what the sections show, and a click on a row
/// chooses it.
#[test]
fn the_adjustments_list_stays_in_reach_from_far_down_the_tab() {
    let app = window(1);
    // Tall enough for all three rows in sight.
    app.window().set_size(slint::LogicalSize::new(
        1500.0,
        900.0 + crate::testing::STRIP_BAR,
    ));
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    settle_layout(&app);
    let global_at = mask_row(&app, 0)[0].0;

    // Far down: the tint's Amount, at the foot of the tab, is in
    // the view under the list.
    let (amount, _) = crate::testing::by_id(&app, "TintSection::amount-slider");
    assert!(app.get_panel_scroll() < -1500.0, "the sections scrolled");
    let global = mask_row(&app, 0);
    assert_eq!(global.len(), 1);
    assert_eq!(global[0].0.y, global_at.y, "the list does not scroll");
    let foot = placed_id(&app, "AdjustmentsList::new-mask-button")[0];
    assert!(
        foot.0.y + foot.1.height <= amount.y,
        "the list is above the view"
    );
    let (at, size) = global[0];
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(app.get_target(), 0);
    assert_eq!(state.borrow().develop.target, None);

    // And from far down to another mask.
    app.invoke_target_changed(1);
    settle_layout(&app);
    crate::testing::by_id(&app, "TintSection::amount-slider");
    assert!(app.get_panel_scroll() < -1500.0, "the sections scrolled");
    let second = mask_row(&app, 2);
    assert_eq!(second.len(), 1);
    let (at, size) = second[0];
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(app.get_target(), 2);
    assert_eq!(state.borrow().develop.target, Some(1));
}

/// A long list holds at most six rows and scrolls inside itself,
/// so New mask and the sections under it keep their place; the
/// chosen row is kept in sight, at the list's foot after New mask
/// and back at its head on Global.
#[test]
fn a_long_adjustments_list_scrolls_inside_itself() {
    let app = window(1);
    // A tall desktop window, the whole of the mask's section on it
    // with Refine edge under the toggles.
    app.window().set_size(slint::LogicalSize::new(
        1500.0,
        1000.0 + crate::testing::STRIP_BAR,
    ));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    settle_layout(&app);
    // Global alone: the list's top, and how far below it New mask is.
    let top = mask_row(&app, 0)[0].0.y;
    let alone = placed_id(&app, "AdjustmentsList::new-mask-button")[0].0.y - top;
    app.invoke_new_mask();
    settle_layout(&app);
    let pitch = mask_row(&app, 1)[0].0.y - top;
    assert!(pitch > 0.0);

    for _ in 1..10 {
        app.invoke_new_mask();
    }
    settle_layout(&app);
    assert_eq!(app.get_target(), 10);
    let new_mask = placed_id(&app, "AdjustmentsList::new-mask-button")[0];
    assert!(
        (new_mask.0.y - top - (alone + 5.0 * pitch)).abs() < 1.0,
        "six rows shown, not eleven: New mask {} below the list's top",
        new_mask.0.y - top
    );
    let chosen = mask_row(&app, 10)[0];
    assert!(chosen.0.y >= top - 0.5, "the chosen row is in sight");
    assert!(chosen.0.y + chosen.1.height <= new_mask.0.y);
    // Scrolled up out of the list, and so out of sight.
    assert!(mask_row(&app, 0).is_empty(), "Global scrolled out");

    app.invoke_target_changed(0);
    settle_layout(&app);
    let global = mask_row(&app, 0)[0];
    assert!((global.0.y - top).abs() < 0.5, "Global back at the head");
    let (at, size) = mask_row(&app, 3)[0];
    assert!(at.y + size.height <= new_mask.0.y);
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(app.get_target(), 3);

    // Deleted down to three masks from the list's foot (a delete
    // leaves Global chosen), it is short again and nothing is
    // left scrolled away.
    for last in (4..=10).rev() {
        app.invoke_target_changed(last);
        settle_layout(&app);
        app.invoke_delete_adjustment();
        settle_layout(&app);
    }
    assert_eq!(app.get_adjustment_names().row_count(), 4);
    let global = mask_row(&app, 0)[0];
    assert!((global.0.y - top).abs() < 0.5, "Global at the head again");
    let new_mask = placed_id(&app, "AdjustmentsList::new-mask-button")[0];
    assert!((new_mask.0.y - top - (alone + 3.0 * pitch)).abs() < 1.0);
}

/// Folded, the list is its header alone, and the header names
/// the chosen row.
#[test]
fn the_folded_adjustments_list_names_the_chosen_row() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    app.set_collapsed_adjustments(true);
    settle_layout(&app);
    assert!(
        placed_id(&app, "AdjustmentsList::new-mask-button").is_empty(),
        "the rows are folded away"
    );
    assert!(mask_row(&app, 1).is_empty() && mask_row(&app, 2).is_empty());
    // The header's note, and the mask section's heading, which
    // shows the name as typed.
    let said = |section: &str, part: &str| {
        crate::testing::section_part(&app, section, part)
            .and_then(|e| e.accessible_label())
            .map(|l| l.to_string())
    };
    let name = app.get_adjustment_names().row_data(1).unwrap().to_string();
    assert_eq!(
        said("AdjustmentsList", "Section::note-text"),
        Some(name.clone())
    );
    assert_eq!(
        said("AdjustmentsSection", "Section::owner-text"),
        Some(name)
    );
}

/// Where the panel's view ends: what a list in the panel would push
/// down past the window's foot.
fn footer_y(app: &App) -> f32 {
    let (at, size) = placed_id(app, "App::panel-view")
        .last()
        .copied()
        .expect("the panel's view");
    at.y + size.height
}

/// In a short window, or under a tall scope, the list gives up
/// rows before the panel gives up room: with ten masks, the footer
/// is where it is on Develop, not pushed down under the strip,
/// whichever scope is over the panel.
#[test]
fn a_short_panel_keeps_its_footer_with_a_long_list() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    for _ in 0..10 {
        app.invoke_new_mask();
    }
    let shown = |app: &App| (0..=10).filter(|i| !mask_row(app, *i).is_empty()).count();
    for scope in ["RGB", "Wave", "Vector"] {
        app.set_scope(scope.into());
        // Heights of the body, under the top bar.
        for height in [670.0, 700.0, 800.0, 900.0] {
            app.window().set_size(slint::LogicalSize::new(
                1500.0,
                height + crate::testing::TOP_BAR,
            ));
            app.set_panel_tab("Develop".into());
            settle_layout(&app);
            let develop = footer_y(&app);
            app.set_panel_tab("Masks".into());
            settle_layout(&app);
            let rows = shown(&app);
            // The vectorscope is as tall as the panel is wide:
            // under it, below about 780 px, even one row and New
            // mask are more than the panel has.
            if scope != "Vector" || height >= 800.0 {
                assert!(
                    (footer_y(&app) - develop).abs() < 0.5,
                    "{scope} at {height}: the footer stays put"
                );
            }
            assert!(rows >= 1, "{scope} at {height}: a row in sight");
            // A row is given up before the sections' view goes
            // under 214 px (`sections-view` in mask.slint).
            let view =
                i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "App::panel-view")
                    .next()
                    .expect("the sections' view")
                    .size()
                    .height;
            assert!(
                rows == 1 || view >= 213.5,
                "{scope} at {height}: {rows} rows over a view of {view}"
            );
            assert!(
                !mask_row(&app, 10).is_empty(),
                "{scope} at {height}: the chosen row is in sight"
            );
        }
    }
    // And with the room, all six.
    app.set_scope("RGB".into());
    app.window().set_size(slint::LogicalSize::new(
        1500.0,
        1100.0 + crate::testing::TOP_BAR,
    ));
    settle_layout(&app);
    assert_eq!(shown(&app), 6, "six rows in a tall window");
}

/// The pinned list leaves the sections their room in a short window
/// (issue 157): with one, four, or twelve masks, at 720 to 1000 px
/// high, the sections' view keeps at least 214 px unless the list is
/// down to one row; the first section's controls
/// are wholly under the list's foot at the top, and again as Tab
/// reaches each of them; and the sections scroll down to their foot
/// and no further.
#[test]
fn the_masks_sections_keep_their_room_under_the_list() {
    use crate::testing::{assert_panel_in_range, panel_to_end, press};
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    for masks in [1usize, 4, 12] {
        let app = window(1);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_panel_tab("Masks".into());
        for _ in 0..masks {
            app.invoke_new_mask();
        }
        app.invoke_target_changed(1);
        for height in [720.0, 768.0, 800.0, 900.0, 1000.0] {
            let what = format!("{masks} masks at {height} px");
            // The panel's room at each height, the strip's bar added.
            app.window().set_size(slint::LogicalSize::new(
                1500.0,
                height + crate::testing::STRIP_BAR,
            ));
            app.set_panel_scroll(0.0);
            settle_layout(&app);
            let one = |id: &str| {
                ElementHandle::find_by_element_id(&app, id)
                    .next()
                    .unwrap_or_else(|| panic!("{what}: no {id}"))
            };
            let edges = |id: &str| {
                let e = one(id);
                let top = e.absolute_position().y;
                (top, top + e.size().height)
            };
            let (_, list_foot) = edges("App::list-foot");
            let (view_top, view_bottom) = edges("App::panel-view");
            assert!(
                view_top >= list_foot - 0.5,
                "{what}: the view starts under the list"
            );
            let pitch = 30.0;
            let rows = ((one("AdjustmentsList::frame").size().height - 2.0) / pitch).round();
            assert!(rows >= 1.0, "{what}: a row in sight");
            // The floor (`sections-view` in mask.slint): rows go
            // before the view goes under 214 px, down to one; and
            // where one row leaves 214 px, the view has them.
            let view = view_bottom - view_top;
            let one_row_view = view + (rows - 1.0) * pitch;
            assert!(
                rows <= 1.0 || view >= 213.5,
                "{what}: {rows} rows over a view of {view}"
            );
            assert!(
                one_row_view < 213.5 || view >= 213.5,
                "{what}: a view of {view} where one row would leave {one_row_view}"
            );
            let in_view = |id: &str| {
                let (top, bottom) = edges(id);
                assert!(
                    top >= list_foot && top >= view_top && bottom <= view_bottom + 0.5,
                    "{what}: {id} at {top}..{bottom}, the list's foot at {list_foot}, \
                     the view {view_top}..{view_bottom}"
                );
                (top, bottom)
            };

            // At the top, and through the section by Tab from its name.
            let (top, bottom) = in_view("AdjustmentsSection::name-field");
            let name = one("AdjustmentsSection::name-field");
            let x = name.absolute_position().x + name.size().width / 2.0;
            click(&app, x, (top + bottom) / 2.0);
            settle_layout(&app);
            assert!(
                app.global::<crate::Typing>().get_boxes() > 0,
                "{what}: the name took the keys"
            );
            let keys = app.global::<crate::SliderKeys>();
            for (id, slider) in [
                ("AdjustmentsSection::show-mask-toggle", false),
                ("AdjustmentsSection::invert-toggle", false),
                ("AdjustmentsSection::refine-slider", true),
                ("AdjustmentsSection::opacity-slider", true),
            ] {
                press(&app, Key::Tab);
                settle_layout(&app);
                let (top, _) = in_view(id);
                // The control Tab reached: a slider says where the
                // keys are, a switch flips at a space (and back).
                if slider {
                    assert_ne!(keys.get_holder(), 0, "{what}: {id} has the keys");
                    assert!(
                        (keys.get_reveal_y() - top).abs() < 0.5,
                        "{what}: {id} has the keys"
                    );
                } else {
                    let checked = || one(id).accessible_checked();
                    let before = checked();
                    press(&app, " ");
                    assert_ne!(checked(), before, "{what}: {id} has the keys");
                    press(&app, " ");
                    assert_eq!(checked(), before);
                }
            }
            press(&app, Key::Escape);

            // The sections' foot, the last control on it, in view; and
            // no further (§693).
            panel_to_end(&app);
            settle_layout(&app);
            let (_, sections_foot) = edges("App::panel-sections");
            let (_, view_bottom) = edges("App::panel-view");
            assert!(
                (sections_foot - view_bottom).abs() < 0.5,
                "{what}: the sections end at {sections_foot}, the view at {view_bottom}"
            );
            app.set_panel_scroll(app.get_panel_scroll() - 500.0);
            settle_layout(&app);
            assert_panel_in_range(&app, &what);
        }
    }
}

/// The chosen row is in sight when the list is built again: on
/// coming back to the Masks tab, and when the rows change under a
/// target that does not.
#[test]
fn the_chosen_row_is_in_sight_when_the_list_comes_back() {
    let app = window(1);
    // Tall enough for rows to scroll under the wheel.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 900.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    for _ in 0..10 {
        app.invoke_new_mask();
    }
    app.invoke_target_changed(9);
    settle_layout(&app);
    assert_eq!(mask_row(&app, 9).len(), 1);
    app.set_panel_tab("Develop".into());
    settle_layout(&app);
    app.set_panel_tab("Masks".into());
    settle_layout(&app);
    assert_eq!(mask_row(&app, 9).len(), 1, "Mask 9 in sight again");

    // Global chosen and the list scrolled to its foot by the wheel,
    // then fewer rows with Global still chosen and the list as tall
    // as before, as another photo or an undo leaves it: the list
    // shows the chosen row again, Global at its head.
    app.invoke_target_changed(0);
    settle_layout(&app);
    let (global, size) = mask_row(&app, 0)[0];
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(global.x + size.width / 2.0, global.y + 40.0),
            delta_x: 0.0,
            delta_y: -400.0,
        });
    settle_layout(&app);
    assert!(mask_row(&app, 0).is_empty(), "the wheel scrolled the list");
    let names: Vec<slint::SharedString> = std::iter::once("Global".into())
        .chain((1..=8).map(|i| format!("Mask {i}").into()))
        .collect();
    app.set_adjustment_names(std::rc::Rc::new(slint::VecModel::from(names)).into());
    app.set_adjustment_on(std::rc::Rc::new(slint::VecModel::from(vec![true; 8])).into());
    settle_layout(&app);
    let head = mask_row(&app, 0);
    assert_eq!(head.len(), 1, "Global in sight");
    assert_eq!(head[0].0.y, global.y, "Global at the head");
}

/// In a window short enough for a one-row list, the wheel moves the
/// list a row a notch, so every row is in reach: with two masks and the
/// last chosen, a notch up shows Mask 1, which Slint's 60 px notch
/// stepped over. With three masks too, each row in turn on the way up
/// and back down.
#[test]
fn a_one_row_list_reaches_every_row_by_the_wheel() {
    use i_slint_backend_testing::ElementHandle;
    for masks in [2usize, 3] {
        let app = window(1);
        app.window().set_size(slint::LogicalSize::new(
            1500.0,
            720.0 + crate::testing::STRIP_BAR,
        ));
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_panel_tab("Masks".into());
        for _ in 0..masks {
            app.invoke_new_mask();
        }
        settle_layout(&app);
        let frame = ElementHandle::find_by_element_id(&app, "AdjustmentsList::frame")
            .next()
            .expect("the list");
        assert!(
            (frame.size().height - 32.0).abs() < 0.5,
            "{masks} masks: one row, not {}",
            frame.size().height
        );
        let (at, size) = (frame.absolute_position(), frame.size());
        let shown = |app: &App| {
            (0..=masks)
                .filter(|i| !mask_row(app, *i).is_empty())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&app), vec![masks], "the new mask in sight");
        let notch = |app: &App, dy: f32| {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(
                        at.x + size.width / 2.0,
                        at.y + size.height / 2.0,
                    ),
                    delta_x: 0.0,
                    delta_y: dy,
                });
            settle_layout(app);
        };
        // Up a row a notch to Global, and down again to the last.
        for row in (0..masks).rev() {
            notch(&app, 60.0);
            assert_eq!(shown(&app), vec![row], "{masks} masks: up to row {row}");
        }
        for row in 1..=masks {
            notch(&app, -60.0);
            assert_eq!(shown(&app), vec![row], "{masks} masks: down to row {row}");
        }
        // A touchpad's small deltas add up to a notch before a row
        // moves, and it lands on the row.
        for _ in 0..3 {
            notch(&app, 20.0);
        }
        assert_eq!(
            shown(&app),
            vec![masks - 1],
            "{masks} masks: a touchpad's notch"
        );
    }
}

/// The bar's thumb in a one-row list is half its track, so it can be
/// dragged, and a drag lands the list on a whole row.
#[test]
fn a_one_row_lists_thumb_drags_a_row_at_a_time() {
    use crate::testing::drag;
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window().set_size(slint::LogicalSize::new(
        1500.0,
        720.0 + crate::testing::STRIP_BAR,
    ));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    for _ in 0..3 {
        app.invoke_new_mask();
    }
    app.invoke_target_changed(0);
    settle_layout(&app);
    let frame = ElementHandle::find_by_element_id(&app, "AdjustmentsList::frame")
        .next()
        .expect("the list");
    let (at, size) = (frame.absolute_position(), frame.size());
    assert!((size.height - 32.0).abs() < 0.5, "one row");
    let shown = |app: &App| {
        (0..=3)
            .filter(|i| !mask_row(app, *i).is_empty())
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&app), vec![0]);
    // Four rows over a 30 px view: a track of 22 px, a thumb of 11 from
    // 4 px down, 11 px of travel for 90 px of scroll.
    let x = at.x + size.width - 4.0;
    let thumb = at.y + 1.0 + 4.0 + 5.5;
    drag(&app, &[(x, thumb), (x, thumb + 2.0), (x, thumb + 4.0)]);
    settle_layout(&app);
    assert_eq!(shown(&app), vec![1], "4 px of thumb, 33 px: row 1");
    // From row 1's place, 30 px of 90 along: on to the foot.
    let thumb = at.y + 1.0 + 4.0 + 11.0 * 30.0 / 90.0 + 5.5;
    drag(&app, &[(x, thumb), (x, thumb + 10.0), (x, thumb + 20.0)]);
    settle_layout(&app);
    assert_eq!(shown(&app), vec![3], "the thumb to the end: the last row");
}

/// A drag on the list's foot sets how many rows show, a row at a time,
/// and the count is kept for the next start; a click's wobble sets
/// nothing, a drag brought back leaves the count as it was, a drag far
/// down stops short of squeezing the sections, and a double-click on
/// the foot hands the count back to the window. The foot takes presses
/// below the list's bottom line as well as above it.
#[test]
fn the_lists_foot_sets_its_rows_and_they_are_kept() {
    use crate::testing::drag;
    use i_slint_backend_testing::ElementHandle;
    let short = |app: &App| {
        app.window().set_size(slint::LogicalSize::new(
            1500.0,
            800.0 + crate::testing::STRIP_BAR,
        ));
        app.set_panel_tab("Masks".into());
        for _ in 0..5 {
            app.invoke_new_mask();
        }
        settle_layout(app);
    };
    let rows = |app: &App| {
        let frame = ElementHandle::find_by_element_id(app, "AdjustmentsList::frame")
            .next()
            .expect("the list");
        ((frame.size().height - 2.0) / 30.0).round() as i32
    };
    // Where on the foot: 0 its top, 1 its bottom, inside it.
    let foot = |app: &App, at: f32| {
        let e = ElementHandle::find_by_element_id(app, "AdjustmentsList::foot-edge")
            .next()
            .expect("the list's foot");
        let (p, s) = (e.absolute_position(), e.size());
        (p.x + s.width / 2.0, p.y + 0.5 + (s.height - 1.0) * at)
    };
    let frame_foot = |app: &App| {
        let e = ElementHandle::find_by_element_id(app, "AdjustmentsList::frame")
            .next()
            .expect("the list");
        e.absolute_position().y + e.size().height
    };
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    short(&app);
    assert_eq!(rows(&app), 1, "one row in a short window");
    assert_eq!(crate::panel::sizes::mask_rows(&app), None);
    // A click that wobbles a pixel sets nothing.
    let (x, y) = foot(&app, 0.5);
    drag(&app, &[(x, y), (x, y + 1.0), (x, y + 1.0)]);
    settle_layout(&app);
    assert_eq!(rows(&app), 1, "a wobble: still the window's row");
    assert_eq!(app.get_mask_rows(), 0);
    assert_eq!(crate::panel::startup::remember(&app).mask_rows, None);
    // Pressed below the list's bottom line.
    let (x, y) = foot(&app, 1.0);
    assert!(y > frame_foot(&app), "{y} under the list's foot");
    drag(&app, &[(x, y), (x, y + 30.0), (x, y + 62.0)]);
    settle_layout(&app);
    assert_eq!(rows(&app), 3, "two rows more");
    assert!(
        mask_row(&app, 5).len() == 1,
        "the chosen row still in sight"
    );
    let kept = crate::panel::startup::remember(&app);
    assert_eq!(kept.mask_rows, Some(3));
    let text = serde_json::to_string(&kept).unwrap();
    let read_back: crate::settings::Settings = serde_json::from_str(&text).unwrap();
    let next = window(1);
    let (_state, _worker) = crate::testing::state_for(&next, Vec::new());
    crate::panel::sizes::show(&next, &read_back);
    short(&next);
    assert_eq!(rows(&next), 3, "three rows at the next start");

    // Up a row and back in one drag: the count kept as it was.
    let (x, y) = foot(&next, 0.5);
    drag(&next, &[(x, y), (x, y - 30.0), (x, y - 2.0)]);
    settle_layout(&next);
    assert_eq!(rows(&next), 3, "a drag brought back");
    assert_eq!(crate::panel::startup::remember(&next).mask_rows, Some(3));

    // Far down: the sections keep a view of 120 px.
    let (x, y) = foot(&next, 0.5);
    drag(&next, &[(x, y), (x, y + 300.0), (x, y + 900.0)]);
    settle_layout(&next);
    let view = ElementHandle::find_by_element_id(&next, "App::panel-view")
        .next()
        .expect("the sections' view")
        .size()
        .height;
    assert!(rows(&next) > 3, "more rows");
    assert!(view >= 119.5, "a view of {view} under {} rows", rows(&next));

    // A double-click: the window's count again, and none kept.
    let (x, y) = foot(&next, 1.0);
    click(&next, x, y);
    click(&next, x, y);
    settle_layout(&next);
    assert_eq!(rows(&next), 1, "the window's one row");
    assert_eq!(crate::panel::sizes::mask_rows(&next), None);
}

/// A mask's bin, a picture and no text, says "Remove" at the
/// pointer once the pointer has rested on it, and the word goes
/// when the pointer leaves and
/// when the bin is pressed.
#[test]
fn a_mask_s_bin_says_remove_after_a_rest_and_the_word_goes_with_a_press() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    let rest_on_bin = || {
        let (x, y) = mask_bin(&app, 1);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
        slint::platform::update_timers_and_animations();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
        slint::platform::update_timers_and_animations();
        (x, y)
    };
    let remove = crate::i18n::text("Remove");
    let away = || {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(2.0, 2.0),
            });
        slint::platform::update_timers_and_animations();
    };

    assert_eq!(app.get_tip_text(), "", "no word before a rest");
    let (x, y) = rest_on_bin();
    assert_eq!(app.get_tip_text(), remove, "the bin's word after a rest");
    away();
    assert_eq!(app.get_tip_text(), "", "gone with the pointer");
    rest_on_bin();
    assert_eq!(app.get_tip_text(), remove);
    click(&app, x, y);
    assert_eq!(app.get_tip_text(), "", "gone with the press");
}

/// Esc puts a mask's tool or a dropper down and its hint with it,
/// and leaves whatever has been written over the hint: a develop's
/// word, a failure, or an export's.
#[test]
fn esc_drops_a_tools_hint_and_leaves_what_replaced_it() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    let filling = "developing... the fill model is at work on Fill 3";
    let lines = [
        "",
        filling,
        "developing...",
        "failed: no memory",
        "exporting 3 frames...",
    ];
    for keep in lines {
        app.invoke_add_shape("Brush".into(), "Add".into());
        assert_eq!(app.get_status(), placing_hint("Brush"));
        if !keep.is_empty() {
            app.set_status(keep.into());
        }
        app.invoke_stop_placing();
        assert_eq!(app.get_placing(), "");
        assert_eq!(app.get_status(), keep, "the Brush");

        app.invoke_pick_started("Range".into());
        assert_eq!(app.get_picking(), "Range");
        if !keep.is_empty() {
            app.set_status(keep.into());
        }
        app.invoke_stop_placing();
        assert_eq!(app.get_picking(), "");
        assert_eq!(app.get_status(), keep, "the dropper");
    }
}

/// One brush row: a Subtract stroke takes from the mask whatever its
/// shapes gave, on a new brush or one already painted, and still
/// does after the edit is saved and read back; an Add joins; an
/// Erase removes the brush's own paint and cut, so on a new brush
/// it leaves the mask alone. A brush asked for under Subtract lands
/// joined by Add with its row on Subtract, and the row goes back to
/// Add when it is put down, after an undo too; under Intersect it
/// keeps the mode.
#[test]
fn the_brush_row_adds_to_and_takes_from_the_mask() {
    use greycard_edit::mask::Sample;
    let bright = Some(Sample {
        lightness: 0.9,
        a: 0.0,
        b: 0.0,
    });
    let aspect = 2000.0 / 3000.0;
    // A window on a frame, its mask holding a Luminance range when
    // `first`.
    let open = |first: bool| {
        let app = window(1);
        let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (3000, 2000);
            st.develop.center = (1500.0, 1000.0);
        }
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        if first {
            app.invoke_add_shape("Luminance".into(), "Add".into());
        }
        (app, state, worker)
    };
    // A stroke with the brush in hand, from (x, 300) to its right.
    let paint = |app: &App, x: f32| {
        app.invoke_place_pressed(x, 300.0, false);
        app.invoke_place_dragged(x + 10.0, 305.0);
        app.invoke_place_dragged(x + 30.0, 315.0);
        app.invoke_place_released();
    };
    let stroke = |app: &App, mode: &str, op: &str| {
        app.set_shape_mode(mode.into());
        app.set_brush_op(op.into());
        app.invoke_add_shape("Brush".into(), mode.into());
        paint(app, 300.0);
    };
    let edit_of = |app: &App, state: &Rc<Shared>| {
        let st = &*state.borrow();
        read_edit(app, &st.develop.edit, st.develop.target)
    };
    let last_brush = |edit: &Edit| {
        let c = edit.adjustments[0].mask.components.last().expect("a shape");
        let Shape::Brush { strokes } = &c.shape else {
            panic!("no brush landed");
        };
        (c.mode, strokes.clone())
    };
    // The mask's weight at `p` for a bright sample, painted, and
    // read back.
    let weights = |edit: &Edit, p: [f32; 2]| {
        let json = serde_json::to_string(edit).unwrap();
        let back: Edit = serde_json::from_str(&json).unwrap();
        [edit.clone(), back].map(|edit| {
            let (mut rasters, mut learned) = (HashMap::new(), HashMap::new());
            let (locals, _) = bake_locals(&edit, &mut rasters, &mut learned, aspect, None);
            locals[0].weight_sampled(p[0], p[1], bright)
        })
    };
    // Subtract on a new brush over the range, under Add and
    // Subtract: a brush joined by Add, its stroke a Subtract, the
    // mask gone there, the row left on Subtract.
    for mode in ["Add", "Subtract"] {
        let (app, state, _worker) = open(true);
        stroke(&app, mode, "Subtract");
        let edit = edit_of(&app, &state);
        let (shape_mode, strokes) = last_brush(&edit);
        assert_eq!((shape_mode, strokes[0].op), (Mode::Add, Op::Subtract));
        for w in weights(&edit, strokes[0].points[0]) {
            assert!(w < 0.01, "{mode}: {w}");
        }
        assert_eq!(app.get_brush_op(), "Subtract", "{mode}: the row");
    }
    // A brush asked for under Subtract with the row on Add cuts too:
    // the shape row's Subtract is the brush row's.
    let (app, state, _worker) = open(true);
    stroke(&app, "Subtract", "Add");
    let edit = edit_of(&app, &state);
    let (shape_mode, strokes) = last_brush(&edit);
    assert_eq!((shape_mode, strokes[0].op), (Mode::Add, Op::Subtract));
    for w in weights(&edit, strokes[0].points[0]) {
        assert!(w < 0.01, "{w}");
    }
    // Put down, the row is back on Add, so the next brush asked for
    // under Add adds.
    app.invoke_stop_placing();
    assert_eq!(app.get_brush_op(), "Add", "the row put back");
    app.set_shape_mode("Add".into());
    app.invoke_add_shape("Brush".into(), "Add".into());
    paint(&app, 600.0);
    let (_, strokes) = last_brush(&edit_of(&app, &state));
    assert_eq!(strokes.last().unwrap().op, Op::Add);
    // After an undo too: the brush asked for under Subtract taken
    // back, the next one asked for under Add adds.
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
        slint::platform::update_timers_and_animations();
    };
    let (app, state, _worker) = open(true);
    settle();
    stroke(&app, "Subtract", "Add");
    settle();
    app.invoke_undo();
    let edit = edit_of(&app, &state);
    assert_eq!(edit.adjustments[0].mask.components.len(), 1);
    app.invoke_stop_placing();
    app.set_shape_mode("Add".into());
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_brush_op(), "Add");
    paint(&app, 300.0);
    let edit = edit_of(&app, &state);
    assert_eq!(edit.adjustments[0].mask.components.len(), 2);
    let (shape_mode, strokes) = last_brush(&edit);
    assert_eq!((shape_mode, strokes[0].op), (Mode::Add, Op::Add), "+ Brush");
    // A brush already painted: Add strokes elsewhere first, then the
    // row on Subtract takes from the range where the testers
    // painted and found nothing happen.
    let (app, state, _worker) = open(true);
    stroke(&app, "Add", "Add");
    app.set_brush_op("Subtract".into());
    paint(&app, 600.0);
    let edit = edit_of(&app, &state);
    let (_, strokes) = last_brush(&edit);
    assert_eq!(strokes.len(), 2, "one brush, two strokes");
    assert_eq!(strokes[1].op, Op::Subtract);
    for w in weights(&edit, strokes[1].points[0]) {
        assert!(w < 0.01, "{w}");
    }
    for w in weights(&edit, strokes[0].points[0]) {
        assert!(w > 0.9, "the first stroke's place: {w}");
    }
    // An Erase over the cut gives the range back.
    app.set_brush_op("Erase".into());
    paint(&app, 600.0);
    let edit = edit_of(&app, &state);
    let (_, strokes) = last_brush(&edit);
    for w in weights(&edit, strokes[1].points[0]) {
        assert!(w > 0.9, "erased: {w}");
    }
    // An Erase on a new brush has nothing of its own to remove.
    let (app, state, _worker) = open(true);
    stroke(&app, "Add", "Erase");
    let edit = edit_of(&app, &state);
    let (shape_mode, strokes) = last_brush(&edit);
    assert_eq!((shape_mode, strokes[0].op), (Mode::Add, Op::Erase));
    for w in weights(&edit, strokes[0].points[0]) {
        assert!(w > 0.9, "{w}");
    }
    // Under Intersect a brush keeps its mode: only where it paints.
    let (app, state, _worker) = open(true);
    stroke(&app, "Intersect", "Add");
    let edit = edit_of(&app, &state);
    let (shape_mode, strokes) = last_brush(&edit);
    assert_eq!((shape_mode, strokes[0].op), (Mode::Intersect, Op::Add));
    for w in weights(&edit, strokes[0].points[0]) {
        assert!(w > 0.9, "{w}");
    }
    // The mask's first shape: a Subtract on nothing is nothing.
    let (app, state, _worker) = open(false);
    stroke(&app, "Add", "Subtract");
    let edit = edit_of(&app, &state);
    let (shape_mode, strokes) = last_brush(&edit);
    assert_eq!((shape_mode, strokes[0].op), (Mode::Add, Op::Subtract));
    for w in weights(&edit, strokes[0].points[0]) {
        assert!(w < 0.01, "{w}");
    }
}

/// The edit's rest, past the save's wait, so each change is its
/// own step.
fn rest() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
    slint::platform::update_timers_and_animations();
}

/// A mask's only shape has its × too: the mask stays, empty, the
/// step says the shape was removed as any other delete's does, and
/// one undo gives the shape back.
#[test]
fn the_last_shape_is_deleted_by_its_cross_and_one_undo_restores_it() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    rest();
    crate::testing::settle(&app);
    assert_eq!(
        crate::testing::count_id(&app, "AdjustmentsSection::remove-shape-button"),
        1
    );
    let (at, size) = crate::testing::by_id(&app, "AdjustmentsSection::remove-shape-button");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    rest();
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments.len(), 1, "the mask stays");
        assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
    }
    let top = app.get_history_rows().row_data(0).unwrap().name;
    assert!(top.ends_with(" shape removed"), "{top}");
    app.invoke_undo();
    let st = state.borrow();
    assert_eq!(st.develop.edit.adjustments.len(), 1);
    assert_eq!(st.develop.edit.adjustments[0].mask.components.len(), 1);
}

/// A straightened frame opened with a linear chosen: before its
/// develop lands the source has no size, and the shape is not
/// drawn rather than drawn through NaN; once it has one, the
/// outline is drawn and every point of it is finite.
#[test]
fn a_straightened_frame_draws_its_linear_only_once_its_size_is_known() {
    let linear = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(linear);
    {
        let mut st = state.borrow_mut();
        st.develop.edit.geometry.angle = 3.0;
        st.develop.source_size = (0, 0);
    }
    {
        let st = state.borrow();
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
        assert_eq!(app.get_geo_angle(), 3.0);
        show_shape(&st, &app, &st.develop.edit);
    }
    assert_eq!(
        app.get_mask_kind(),
        "",
        "nothing drawn on a source of no size"
    );
    state.borrow_mut().develop.source_size = (400, 300);
    {
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
    }
    assert_eq!(app.get_mask_kind(), "Linear");
    assert!(app.get_mask_angle().is_finite());
    let handles = state.borrow().develop.mask_handles.clone();
    // The middle, the two ends and the turn handle.
    assert_eq!(handles.row_count(), 4);
    assert!(handles.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    rest();
}

/// Esc with nothing in hand puts a placed linear's handles down,
/// the shape still chosen; a press on its row or its mask's brings
/// them back, a press on its band does not. With the brush in hand
/// Esc puts the brush down and leaves the handles be.
#[test]
fn esc_puts_a_shapes_handles_down_and_its_row_brings_them_back() {
    use crate::testing::press;
    use slint::platform::Key;
    let linear = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    let (app, state, _worker, base) = body_setup(linear);
    {
        let st = state.borrow();
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    }
    let handles = |app: &App| {
        let pts = [(0.5, 0.375), (0.5, 0.3), (0.5, 0.45)].map(|(u, v)| {
            let (x, y) = source_to_view(&state.borrow(), app, u, v);
            Pt { x, y }
        });
        app.set_mask_handles(ModelRc::new(VecModel::from(pts.to_vec())));
    };
    handles(&app);
    app.set_mask_kind("Linear".into());
    let target = app.get_target();
    press(&app, Key::Escape);
    assert!(app.get_handles_down(), "Esc put the handles down");
    assert_eq!(app.get_mask_kind(), "Linear", "the shape still chosen");
    assert_eq!(app.get_target(), target);
    assert_eq!(
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "CropHandle")
            .count(),
        0,
        "none drawn"
    );
    // Its row, beside its own invert.
    let (at, size) = crate::testing::by_id(&app, "AdjustmentsSection::invert-button");
    click(&app, at.x - 60.0, at.y + size.height / 2.0);
    assert!(!app.get_handles_down(), "the row brought them back");
    press(&app, Key::Escape);
    assert!(app.get_handles_down());
    // Its band on the picture, clear of the handles: the picture's
    // press, not the shape's.
    let p = shown_at(&app, &state, base, 0.15, 0.375);
    click(&app, p.0, p.1);
    assert!(app.get_handles_down(), "the band brought them back");
    // Its mask's row.
    crate::testing::click_key(&app, MASK_ROW, 1);
    assert!(!app.get_handles_down(), "the mask's row brought them back");
    // The brush in hand: Esc is the brush's alone.
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    press(&app, Key::Escape);
    assert_eq!(app.get_placing(), "", "the brush put down");
    assert!(!app.get_handles_down(), "and nothing else");
    handles(&app);
    app.set_mask_kind("Linear".into());
    press(&app, Key::Escape);
    assert!(app.get_handles_down(), "the next Esc is the handles'");
}

/// With no tool in hand and the handles already down (or on a shape
/// with no handles), Esc steps out of the chosen mask back to Global,
/// staying on the Masks tab. A held repeat is ignored so putting a
/// tool or the handles down does not skip straight to Global.
#[test]
fn esc_steps_out_of_a_mask_to_global() {
    use crate::testing::press;
    use slint::platform::{Key, WindowEvent};
    let shape = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    let (app, state, _worker, _base) = body_setup(shape.clone());
    {
        let st = state.borrow();
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    }
    let esc = slint::SharedString::from(Key::Escape);
    draw_handles(&app, &state, &shape);
    app.set_mask_kind("Linear".into());
    assert_eq!(app.get_target(), 1);

    // First Esc puts handles down; a held repeat stays on the mask.
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    assert!(app.get_handles_down(), "first Esc put the handles down");
    assert_eq!(app.get_target(), 1, "still on the mask");
    app.window()
        .dispatch_event(WindowEvent::KeyPressRepeated { text: esc.clone() });
    assert_eq!(app.get_target(), 1, "repeat did not leave the mask");
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc.clone() });

    // Second Esc leaves the mask for Global, staying on the Masks tab.
    press(&app, Key::Escape);
    assert_eq!(app.get_target(), 0, "second Esc stepped out to Global");
    assert_eq!(state.borrow().develop.target, None);
    assert_eq!(app.get_panel_tab(), "Masks");
    assert!(!app.get_handles_down());

    // A mask whose chosen shape has no handles exits on a single Esc.
    app.invoke_target_changed(1);
    assert_eq!(app.get_target(), 1);
    app.set_mask_handles(ModelRc::new(VecModel::default()));
    app.set_mask_kind("Subject".into());
    press(&app, Key::Escape);
    assert_eq!(app.get_target(), 0, "single Esc left a handleless mask");

    // Putting a tool down and holding Esc does not leave the mask either.
    app.invoke_target_changed(1);
    app.set_mask_handles(ModelRc::new(VecModel::default()));
    app.set_mask_kind("Brush".into());
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    assert_eq!(app.get_placing(), "", "Esc put the brush down");
    assert_eq!(app.get_target(), 1, "still on the mask");
    app.window()
        .dispatch_event(WindowEvent::KeyPressRepeated { text: esc.clone() });
    assert_eq!(app.get_target(), 1, "repeat did not leave the mask");
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc });
    press(&app, Key::Escape);
    assert_eq!(app.get_target(), 0, "next fresh Esc left the mask");
}

/// The view points of `shape`'s handles, as the render step draws
/// them.
fn draw_handles(app: &App, state: &Rc<Shared>, shape: &Shape) {
    let pts: Vec<Pt> = shape
        .handles()
        .into_iter()
        .map(|(u, v)| {
            let (x, y) = source_to_view(&state.borrow(), app, u, v);
            Pt { x, y }
        })
        .collect();
    app.set_mask_handles(ModelRc::new(VecModel::from(pts)));
}

/// With its handles down by Esc a shape is not in hand on the
/// picture: a drag over its body, and over where its center handle
/// was, pans as with no shape chosen, and the shape stays as it
/// was with its handles hidden. Its row brings the handles back,
/// and a drag on the body then moves the shape as before.
#[test]
fn a_drag_on_a_shapes_body_pans_once_esc_put_its_handles_down() {
    use crate::testing::press;
    use slint::platform::Key;
    let linear = Shape::Linear {
        from: [0.5, 0.3],
        to: [0.5, 0.45],
        curvature: 0.0,
    };
    for (shape, on_body) in [
        (linear, [(0.15, 0.375), (0.5, 0.375)]),
        (a_radial(0.2, 0.1), [(0.6, 0.375), (0.5, 0.375)]),
    ] {
        let (app, state, _worker, base) = body_setup(shape.clone());
        {
            let st = state.borrow();
            show_edit(&st, &st.develop.edit, &app, st.develop.target);
        }
        draw_handles(&app, &state, &shape);
        app.set_mask_kind(shape.name().into());
        press(&app, Key::Escape);
        assert!(app.get_handles_down(), "Esc put the handles down");
        for (u, v) in on_body {
            let at = shown_at(&app, &state, base, u, v);
            let was_center = state.borrow().develop.center;
            crate::testing::drag(
                &app,
                &[at, (at.0 + 10.0, at.1 + 5.0), (at.0 + 40.0, at.1 + 20.0)],
            );
            assert_eq!(the_shape(&state), shape, "the shape moved at {u}, {v}");
            assert_ne!(
                state.borrow().develop.center,
                was_center,
                "the picture did not pan at {u}, {v}"
            );
            assert!(app.get_handles_down(), "the drag brought them back");
            assert!(!app.get_mask_body_moving());
            assert!(state.borrow().develop.mask_drag.is_none());
        }
        // Its row: the handles back, and the body the shape's again.
        let (at, size) = crate::testing::by_id(&app, "AdjustmentsSection::invert-button");
        click(&app, at.x - 60.0, at.y + size.height / 2.0);
        assert!(!app.get_handles_down(), "the row brought them back");
        draw_handles(&app, &state, &shape);
        let at = shown_at(&app, &state, base, on_body[0].0, on_body[0].1);
        let was_center = state.borrow().develop.center;
        crate::testing::drag(&app, &[at, (at.0, at.1 + 10.0), (at.0, at.1 + 40.0)]);
        assert_ne!(the_shape(&state), shape, "the body drag did not move it");
        assert_eq!(state.borrow().develop.center, was_center, "it panned");
    }
}

/// A tool taken up asks for the shapes again: the handles Esc put
/// down stay back once the tool is put down.
#[test]
fn a_tool_taken_up_brings_the_handles_back() {
    use crate::testing::press;
    use slint::platform::Key;
    let shape = a_radial(0.2, 0.1);
    let (app, state, _worker, _base) = body_setup(shape.clone());
    {
        let st = state.borrow();
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    }
    draw_handles(&app, &state, &shape);
    app.set_mask_kind("Radial".into());
    press(&app, Key::Escape);
    assert!(app.get_handles_down());
    app.invoke_add_shape("Radial".into(), "Add".into());
    assert_eq!(app.get_placing(), "Radial");
    slint::platform::update_timers_and_animations();
    assert!(!app.get_handles_down(), "the tool brought them back");
    press(&app, Key::Escape);
    assert_eq!(app.get_placing(), "", "the tool put down");
    assert!(!app.get_handles_down());
}

/// A mask's row under the pointer lights that mask over the
/// picture in the overlay's red, whatever Show mask says, and the
/// pointer leaving the row puts back what was shown; the chosen
/// mask and Show mask are as they were. The pixels are checked
/// where there is a GPU to draw them.
#[test]
fn a_hovered_masks_row_lights_its_mask() {
    use crate::render::{Renderer, View};
    use slint::platform::WindowEvent;
    let app = window(1);
    // Tall enough for all three rows in sight.
    app.window().set_size(slint::LogicalSize::new(
        1500.0,
        900.0 + crate::testing::STRIP_BAR,
    ));
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (128, 128);
        st.develop.image_size = (128, 128);
        st.develop.zoom = 1.0;
        let disc = |id, name: &str, u| Adjustment {
            id,
            name: name.into(),
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Radial {
                        center: [u, 0.5],
                        radius: [0.1, 0.1],
                        angle: 0.0,
                        feather: 0.0,
                    },
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        st.develop.edit.adjustments = vec![disc(1, "Left", 0.25), disc(2, "Right", 0.75)];
        st.develop.target = Some(0);
        show_names(&st.develop.edit, &app);
    }
    app.set_panel_tab("Masks".into());
    app.set_target(1);
    // The rows of the masks named Left and Right, the first two.
    let at = |i: usize| {
        let (p, size) = crate::testing::by_key(&app, MASK_ROW, i);
        slint::LogicalPosition::new(p.x + size.width / 2.0, p.y + size.height / 2.0)
    };
    let (left, right) = (at(1), at(2));
    let to = |position| {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position })
    };
    let away = slint::LogicalPosition::new(0.0, 0.0);
    let shown = || shown_mask(&app, state.borrow().develop.target);

    // The overlay as the view draws it: red over the right disc's
    // middle or not, and never over the left's.
    let reds = |show: Option<usize>| -> Option<(bool, bool)> {
        let (device, queue) = greycard_viewport::testing::device("hovered_mask_row")?;
        let n = 128usize;
        let image = greycard_core::image::WorkingImage {
            width: n,
            height: n,
            data: vec![0.2; n * n * 3],
        };
        let mut renderer = Renderer::new(&device, &queue);
        renderer.upload(&greycard_render::halves::Halves::from_image(&image, None));
        let mut view = View::blank();
        view.center = (n as f32 / 2.0, n as f32 / 2.0);
        view.plane = (n as f32, n as f32);
        view.frame_size = (n as f32, n as f32);
        let mut st = state.borrow_mut();
        let st = &mut *st;
        view.locals = bake_locals(
            &st.develop.edit,
            &mut st.develop.rasters,
            &mut st.develop.learned,
            1.0,
            None,
        )
        .0;
        view.show_mask = show;
        let target = renderer.render(n as u32, n as u32, &view).0;
        let picture = renderer.read_back(&target).expect("read back");
        let red = |x: u32| {
            let p = picture.get_pixel(x, n as u32 / 2).0;
            p[0] as i32 - p[1] as i32 > 60
        };
        Some((red(32), red(96)))
    };

    assert_eq!(shown(), None);
    to(right);
    assert_eq!(app.get_mask_lit(), 1, "the row under the pointer");
    assert_eq!(shown(), Some(1), "lit with Show mask off");
    if let Some(lit) = reds(shown()) {
        assert_eq!(lit, (false, true), "the right disc painted, the left not");
    }
    to(away);
    assert_eq!(app.get_mask_lit(), -1);
    assert_eq!(shown(), None, "left: nothing shown, as before");
    if let Some(lit) = reds(shown()) {
        assert_eq!(lit, (false, false));
    }

    // The chosen row's bin counts as the row. Its switch does not:
    // the overlay goes down there, so a toggle shows the
    // adjustment's effect alone, and comes back on the row.
    let (row, _) = crate::testing::by_key(&app, MASK_ROW, 2);
    to(slint::LogicalPosition::new(row.x + 8.0 + 7.0, right.y));
    assert_eq!(app.get_mask_lit(), -1, "on the switch");
    assert_eq!(shown(), None, "the overlay down on the switch");
    to(right);
    assert_eq!(app.get_mask_lit(), 1, "back on the row");
    let (x, y) = mask_bin(&app, 1);
    to(slint::LogicalPosition::new(x, y));
    assert_eq!(app.get_mask_lit(), 0, "on the bin");
    to(away);

    // With Show mask on, another row lights its own mask and the
    // chosen one's row its own; leaving puts the chosen back.
    app.set_show_mask(true);
    assert_eq!(shown(), Some(0));
    to(right);
    assert_eq!(shown(), Some(1));
    to(left);
    assert_eq!(shown(), Some(0), "the chosen mask's own row");
    to(away);
    assert_eq!(shown(), Some(0));
    // Off the tab, a row left lit by a tab switch lights nothing.
    to(right);
    app.set_panel_tab("Develop".into());
    assert_eq!(shown(), Some(0));
    app.set_panel_tab("Masks".into());
    to(away);

    assert!(app.get_show_mask(), "Show mask as it was");
    assert_eq!(app.get_target(), 1, "the chosen row as it was");
    assert_eq!(state.borrow().develop.target, Some(0));
}

/// Shift at the press holds a shape: a linear placed or turned by
/// an end lands on a 15-degree step, a radial placed or reached by
/// an axis end is a circle. The history steps are a plain drag's.
#[test]
fn a_shift_drag_holds_a_linear_to_steps_and_a_radial_to_a_circle() {
    // A frame's window, a shape of `kind` placed by a drag from
    // (300, 200) by (dx, dy), then its handle `h` dragged by (60,
    // 25); Shift at both presses when `shift`. The shape after each
    // drag and the history's rows.
    let run = |kind: &str, (dx, dy): (f32, f32), h: i32, shift: bool| {
        let app = window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (3000, 2000);
            st.develop.center = (1500.0, 1000.0);
        }
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        rest();
        app.invoke_add_shape(kind.into(), "Add".into());
        app.set_place_shift(shift);
        app.invoke_place_pressed(300.0, 200.0, false);
        app.invoke_place_dragged(300.0 + dx, 200.0 + dy);
        app.invoke_place_released();
        rest();
        let shape = || {
            let st = state.borrow();
            st.develop.edit.adjustments[0].mask.components[0]
                .shape
                .clone()
        };
        let placed = shape();
        app.invoke_mask_grabbed(h, shift);
        app.invoke_mask_dragged(h, 60.0, 25.0, false, shift);
        app.invoke_mask_dropped();
        rest();
        let rows = app.get_history_rows();
        let steps: Vec<String> = (0..rows.row_count())
            .map(|i| rows.row_data(i).unwrap().name.to_string())
            .collect();
        (placed, shape(), steps)
    };
    let degrees = |s: &Shape| {
        let Shape::Linear { from, to, .. } = *s else {
            panic!("{s:?}")
        };
        (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees()
    };
    let off_step = |a: f32| {
        let r = a.rem_euclid(15.0);
        r.min(15.0 - r)
    };
    let (placed, turned, held_steps) = run("Linear", (300.0, 130.0), 2, true);
    assert!(off_step(degrees(&placed)) < 1e-3, "{placed:?}");
    assert!(off_step(degrees(&turned)) < 1e-3, "{turned:?}");
    let (placed, turned, plain_steps) = run("Linear", (300.0, 130.0), 2, false);
    assert!(off_step(degrees(&placed)) > 1.0, "{placed:?}");
    assert!(off_step(degrees(&turned)) > 1.0, "{turned:?}");
    assert_eq!(held_steps, plain_steps);
    let radii = |s: &Shape| {
        let Shape::Radial { radius, .. } = *s else {
            panic!("{s:?}")
        };
        radius
    };
    let (placed, reached, held_steps) = run("Radial", (100.0, 30.0), 1, true);
    let (p, r) = (radii(&placed), radii(&reached));
    assert!(p[0] == p[1] && r[0] == r[1], "{p:?} {r:?}");
    assert!((r[0] - p[0]).abs() > 1e-3, "the handle reached");
    let (placed, reached, plain_steps) = run("Radial", (100.0, 30.0), 1, false);
    let (p, r) = (radii(&placed), radii(&reached));
    assert!(p[0] != p[1] && r[0] != r[1], "{p:?} {r:?}");
    assert_eq!(held_steps, plain_steps);
}

/// The Depth shape from the panel: its button only where the model is
/// offered; pressed, a whole shape whose sliders are its window, Near
/// never past Far; its map asked once, by the first live Depth shape,
/// for the default window, so the sliders ask nothing again; the map
/// delivered goes to every local that reads it; and without the model
/// the answer is a failure said once, nothing offered to fetch.
#[test]
fn the_depth_shape_comes_from_its_button_and_reads_the_frames_map() {
    use crate::testing::{click_id, count_id};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    // Laid out once offered, then taken away.
    app.set_depth_offered(true);
    crate::testing::by_id(&app, "AdjustmentsSection::depth-button");
    assert_eq!(count_id(&app, "AdjustmentsSection::depth-button"), 1);
    app.set_depth_offered(false);
    assert_eq!(
        count_id(&app, "AdjustmentsSection::depth-button"),
        0,
        "not offered"
    );
    app.set_depth_offered(true);
    click_id(&app, "AdjustmentsSection::depth-button");
    let id = {
        let st = state.borrow();
        let a = &st.develop.edit.adjustments[0];
        assert_eq!(a.mask.components[0].shape, Shape::DEPTH);
        a.id
    };
    assert_eq!(app.get_component_kind(), "Depth");
    for slider in ["depth-slider", "near-fade-slider", "far-fade-slider"] {
        crate::testing::by_id(&app, &format!("AdjustmentsSection::{slider}"));
    }
    let read = |app: &App| {
        let st = state.borrow();
        read_edit(app, &st.develop.edit, st.develop.target)
    };
    app.set_depth_far(0.6);
    app.set_depth_far_feather(0.2);
    assert_eq!(
        read(&app).adjustments[0].mask.components[0].shape,
        Shape::Depth {
            near: 0.0,
            far: 0.6,
            near_feather: 0.0,
            far_feather: 0.2,
        }
    );
    // Far under Near is read as Far at Near.
    app.set_depth_near(0.8);
    app.set_depth_far(0.2);
    let Shape::Depth { near, far, .. } = read(&app).adjustments[0].mask.components[0].shape else {
        panic!()
    };
    assert_eq!((near, far), (0.8, 0.8));
    // No map yet: asked once, for the default window.
    let edit = read(&app);
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        st.develop.edit = edit.clone();
        let (mut locals, _) = bake_locals(
            &edit,
            &mut st.develop.rasters,
            &mut st.develop.learned,
            1.5,
            None,
        );
        assert_eq!(
            depth_locals(&edit, &mut locals, None),
            Some(((id, 0), Shape::DEPTH))
        );
        assert!(locals[0].depth.is_none());
        st.develop.asked.insert((id, 0), Shape::DEPTH);
    }
    // The map made: every Depth shape reads it; nothing asked again.
    let map = |v: u16| {
        Arc::new(greycard_edit::brush::Raster16::from_data(
            1.5,
            16,
            vec![v; 16 * 11],
        ))
    };
    let mine = map(30000);
    let made_on = |copy: Option<&str>, map: &Arc<greycard_edit::brush::Raster16>, edit: &Edit| {
        Outcome::Depth {
            key: (id, 0),
            file: None,
            map: map.clone(),
            made_for: crate::ai::DepthFor::of(copy.map(Arc::from), edit, 0),
            provider: Some("CPU"),
            seconds: 0.1,
        }
    };
    let made = |map: &Arc<greycard_edit::brush::Raster16>, edit: &Edit| made_on(None, map, edit);
    crate::panel::deliver::deliver(&app, made(&mine, &edit));
    let held = |st: &State| crate::panel::mask::depth_held(st);
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        assert!(st.develop.asked.is_empty());
        let depth = held(st);
        assert!(Arc::ptr_eq(depth.as_ref().unwrap(), &mine));
        let (mut locals, _) = bake_locals(
            &edit,
            &mut st.develop.rasters,
            &mut st.develop.learned,
            1.5,
            None,
        );
        assert_eq!(depth_locals(&edit, &mut locals, depth.as_ref()), None);
        assert!(
            locals[0]
                .depth
                .as_ref()
                .is_some_and(|d| Arc::ptr_eq(&d.0, &mine))
        );
        st.develop.asked.insert((id, 0), Shape::DEPTH);
    }
    // Another copy's map, its lens apart, answered late: not drawn on
    // this one, and its ask still out.
    let mut other = edit.clone();
    other.lens.enabled = !other.lens.enabled;
    crate::panel::deliver::deliver(&app, made(&map(9), &other));
    {
        let st = state.borrow();
        assert!(Arc::ptr_eq(held(&st).as_ref().unwrap(), &mine));
        assert!(st.develop.asked.contains_key(&(id, 0)));
    }
    // This copy's lens moved: its older map is drawn until the new one
    // lands, which then takes its place.
    state.borrow_mut().develop.edit = other.clone();
    assert!(Arc::ptr_eq(held(&state.borrow()).as_ref().unwrap(), &mine));
    let new = map(20000);
    crate::panel::deliver::deliver(&app, made(&new, &other));
    assert!(Arc::ptr_eq(held(&state.borrow()).as_ref().unwrap(), &new));
    // Another copy opened (another version of the file, its lens as
    // the first's): this copy's map goes, and this copy's late answer
    // is not drawn on it.
    {
        let mut st = state.borrow_mut();
        st.develop.edit = edit.clone();
        crate::panel::mask::learned_anew(&mut st, Some(Arc::from("b")));
        assert!(held(&st).is_none());
    }
    crate::panel::deliver::deliver(&app, made(&map(7), &other));
    assert!(held(&state.borrow()).is_none());
    // Nor is the first copy's late answer under the same lens and
    // turns: the copy tells them apart. This copy's own then lands.
    crate::panel::deliver::deliver(&app, made(&map(8), &edit));
    assert!(held(&state.borrow()).is_none(), "another copy's");
    let b = map(9000);
    crate::panel::deliver::deliver(&app, made_on(Some("b"), &b, &edit));
    assert!(Arc::ptr_eq(held(&state.borrow()).as_ref().unwrap(), &b));
    // A window written crossed shows in order on the sliders.
    show_range(
        &Shape::Depth {
            near: 0.7,
            far: 0.2,
            near_feather: 0.05,
            far_feather: 0.1,
        },
        &app,
    );
    assert_eq!(
        (
            app.get_depth_near(),
            app.get_depth_far(),
            app.get_depth_near_feather(),
            app.get_depth_far_feather()
        ),
        (0.2, 0.7, 0.1, 0.05)
    );
    // The worker's answer that the model is not in the store (taken
    // from it since the ask): a failure, as any learned mask's.
    {
        let mut st = state.borrow_mut();
        st.develop.depth = None;
        st.develop.asked.clear();
        st.develop.asked.insert((id, 0), Shape::DEPTH);
    }
    crate::panel::deliver::deliver(
        &app,
        Outcome::MaskFailed {
            key: (id, 0),
            message: "the Depth model is not downloaded".into(),
        },
    );
    assert!(app.get_status().contains("not downloaded"));
    {
        let mut st = state.borrow_mut();
        st.develop.store = None;
        assert!(st.develop.masks_failed.contains_key(&(id, 0)));
    }
    // The model placed in the store by hand since: the shape that
    // failed for want of it asked again as the Masks tab is shown, though
    // the button was offered already (a model listed for download is).
    let dir = crate::testing::scratch_dir("depth-offer");
    let store = greycard_ai::Store::at(dir.join("models"));
    let file = &greycard_ai::DEPTH.files[0];
    let path = store.path(&greycard_ai::DEPTH, file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::File::create(&path)
        .unwrap()
        .set_len(file.bytes)
        .unwrap();
    app.set_depth_offered(true);
    state.borrow_mut().develop.store = Some(store);
    app.invoke_tab_changed("Masks".into());
    assert!(app.get_depth_offered());
    {
        let st = state.borrow();
        assert!(!st.develop.masks_failed.contains_key(&(id, 0)));
        assert!(!st.develop.asked.contains_key(&(id, 0)), "to be asked");
        assert!(!st.develop.mask_tries.contains_key(&(id, 0)));
    }
    crate::testing::remove_dir_retry(&dir);
}

/// The Depth shape's Range, one slider with Near and Far its ends: a
/// screen reader meets each end as a slider of its own; an end dragged
/// past the other pushes it along, either way; the keys step the
/// focused end, and pushing works the same from them; and the edit
/// reads the two ends as the two sliders wrote them, Near and Far.
#[test]
fn the_depth_range_pushes_one_end_along_the_other() {
    use crate::testing::{click_id, press, press_shift, range_end, range_end_at};
    use i_slint_backend_testing::{AccessibleRole, mock_elapsed_time};
    use slint::platform::Key;
    const RANGE: &str = "AdjustmentsSection::depth-slider";
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.set_depth_offered(true);
    click_id(&app, "AdjustmentsSection::depth-button");
    assert_eq!(app.get_component_kind(), "Depth");
    let read = |app: &App| {
        let st = state.borrow();
        let Shape::Depth { near, far, .. } = read_edit(app, &st.develop.edit, st.develop.target)
            .adjustments[0]
            .mask
            .components[0]
            .shape
        else {
            panic!("a Depth shape")
        };
        (near, far)
    };
    let ends = || (app.get_depth_near(), app.get_depth_far());
    let close =
        |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4;
    let set = |near: f32, far: f32| {
        app.set_depth_near(near);
        app.set_depth_far(far);
        // A press now is never the second of a double-click.
        mock_elapsed_time(std::time::Duration::from_secs(2));
    };
    // A new shape's window, read as it is.
    assert_eq!(ends(), (0.0, 0.3));
    assert_eq!(read(&app), (0.0, 0.3));

    // Each end a slider to a screen reader, named and valued as the
    // two sliders were.
    set(0.2, 0.6);
    for (end, label, value) in [("low", "Near", "20"), ("high", "Far", "60")] {
        let e = range_end(&app, RANGE, end);
        assert_eq!(e.accessible_role(), Some(AccessibleRole::Slider), "{end}");
        assert_eq!(e.accessible_label().as_deref(), Some(label));
        assert_eq!(e.accessible_value().as_deref(), Some(value));
        assert_eq!(e.accessible_value_minimum(), Some(0.0));
        assert_eq!(e.accessible_value_maximum(), Some(1.0));
        assert_eq!(e.accessible_value_step(), Some(0.01));
        assert_eq!(e.accessible_enabled(), Some(true));
    }
    range_end(&app, RANGE, "high").invoke_accessible_increment_action();
    assert!(close(ends(), (0.2, 0.61)), "{:?}", ends());
    range_end(&app, RANGE, "low").invoke_accessible_decrement_action();
    assert!(close(ends(), (0.19, 0.61)), "{:?}", ends());

    // Near dragged past Far, to the track's far end: Far goes with it.
    let (at, size) = crate::testing::by_id(&app, RANGE);
    set(0.2, 0.6);
    let (x, y) = range_end_at(&app, RANGE, "low");
    crate::testing::drag(
        &app,
        &[(x, y), (x + 10.0, y), (at.x + size.width + 20.0, y)],
    );
    assert_eq!(ends(), (1.0, 1.0));
    assert_eq!(read(&app), (1.0, 1.0));
    // Far dragged past Near, to the start: Near goes with it.
    set(0.4, 0.6);
    let (x, y) = range_end_at(&app, RANGE, "high");
    crate::testing::drag(&app, &[(x, y), (x - 10.0, y), (at.x - 20.0, y)]);
    assert_eq!(ends(), (0.0, 0.0));
    assert_eq!(read(&app), (0.0, 0.0));

    // The keys: a press on Near's handle gives it them, moving nothing.
    set(0.2, 0.6);
    let (x, y) = range_end_at(&app, RANGE, "low");
    click(&app, x, y);
    assert_eq!(ends(), (0.2, 0.6));
    // At Far, a step up pushes it; a step down leaves it.
    app.set_depth_near(0.6);
    press(&app, Key::UpArrow);
    assert!(close(ends(), (0.61, 0.61)), "{:?}", ends());
    press(&app, Key::DownArrow);
    assert!(close(ends(), (0.6, 0.61)), "{:?}", ends());
    press_shift(&app, Key::UpArrow);
    assert!(close(ends(), (0.7, 0.7)), "{:?}", ends());
    press(&app, "-");
    assert!(close(ends(), (0.69, 0.7)), "{:?}", ends());
    // Period gives Far the keys: a step down at Near pushes it down.
    press(&app, ".");
    press(&app, Key::DownArrow);
    assert!(close(ends(), (0.69, 0.69)), "{:?}", ends());
    press_shift(&app, Key::DownArrow);
    assert!(close(ends(), (0.59, 0.59)), "{:?}", ends());
    press(&app, "+");
    assert!(close(ends(), (0.59, 0.6)), "{:?}", ends());
    // Comma gives them back to Near.
    press(&app, ",");
    press(&app, Key::DownArrow);
    assert!(close(ends(), (0.58, 0.6)), "{:?}", ends());
    assert!(close(read(&app), ends()), "{:?}", read(&app));
}

/// A window holding `store` and the open edit's masks of `shapes`,
/// one shape a mask, at keys `(7, 0)`, `(8, 0)` and on, asked for
/// once: the window, its state, the keys, and the worker kept alive.
fn masks_asked(
    store: Option<greycard_ai::Store>,
    shapes: &[Shape],
) -> (
    App,
    Rc<Shared>,
    Vec<crate::ai::Key>,
    Rc<crate::worker::Worker>,
) {
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, Vec::new());
    let keys: Vec<crate::ai::Key> = (0..shapes.len()).map(|i| (7 + i as u64, 0)).collect();
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        st.develop.store = store;
        for (key, shape) in keys.iter().zip(shapes) {
            st.develop.edit.adjustments.push(greycard_edit::Adjustment {
                id: key.0,
                mask: greycard_edit::Mask {
                    components: vec![greycard_edit::mask::Component {
                        shape: shape.clone(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        let wants = keys.iter().copied().zip(shapes.iter().cloned()).collect();
        ask_for(st, &app, wants);
    }
    (app, state, keys, worker)
}

/// An empty store under `dir`.
fn empty_store(dir: &std::path::Path) -> Option<greycard_ai::Store> {
    Some(greycard_ai::Store::at(dir.join("models")))
}

/// `model`'s files in `store`, at their lengths (`have` goes by those).
fn place(store: &greycard_ai::Store, model: &greycard_ai::Model) {
    for f in model.files {
        let path = store.path(model, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
}

/// A Depth shape whose model is not in the store offers its fetch, as
/// every learned mask's does: the sheet opens on the Depth model, the
/// shape is neither failed nor asked of the worker, and a draw while
/// the sheet is up offers nothing more. Fetched, the map is asked for.
#[test]
fn a_depth_shape_without_its_model_offers_the_fetch_and_is_not_failed() {
    let dir = crate::testing::scratch_dir("depth-fetch-offer");
    let (app, state, keys, _worker) = masks_asked(empty_store(&dir), &[Shape::DEPTH]);
    let key = keys[0];
    if let Err(why) = greycard_ai::runtime::status() {
        // Without ONNX Runtime the model is not offered: taken as
        // declined, the line says why, as for every learned mask.
        greycard_ai::runtime::absent_in_test(why);
        crate::testing::remove_scratch(state, &dir);
        return;
    }
    {
        let st = state.borrow();
        assert!(app.get_fetch_open());
        assert_eq!(
            st.sheets.fetch,
            Some(crate::Fetch::Model(&greycard_ai::DEPTH))
        );
        assert!(!st.develop.masks_failed.contains_key(&key), "not failed");
        assert!(!st.develop.mask_tries.contains_key(&key));
        assert!(!st.develop.asked.contains_key(&key), "not asked yet");
        assert!(!app.get_status().contains("not downloaded"));
    }
    // Drawn again with the sheet up: waits, nothing failed or asked.
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        ask_for(st, &app, vec![(key, Shape::DEPTH)]);
        assert_eq!(
            st.sheets.fetch,
            Some(crate::Fetch::Model(&greycard_ai::DEPTH))
        );
        assert!(!st.develop.masks_failed.contains_key(&key));
        assert!(!st.develop.asked.contains_key(&key));
    }
    // Yes: the fetch is sent. Landed (the file in the store), the next
    // draw asks the worker for the map.
    app.invoke_fetch_answered(true);
    assert_eq!(
        state.borrow().sheets.models.sent,
        vec![greycard_ai::DEPTH.id]
    );
    place(
        state.borrow().develop.store.as_ref().unwrap(),
        &greycard_ai::DEPTH,
    );
    crate::panel::deliver::deliver(
        &app,
        Outcome::Fetched {
            model: &greycard_ai::DEPTH,
        },
    );
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        ask_for(st, &app, vec![(key, Shape::DEPTH)]);
        assert_eq!(st.develop.asked.get(&key), Some(&Shape::DEPTH), "asked");
        assert!(!st.develop.masks_failed.contains_key(&key));
        assert!(st.sheets.fetch.is_none());
    }
    crate::testing::remove_scratch(state, &dir);
}

/// A learned shape added by its button with no model in the store,
/// and every download it is offered declined. `more` shapes are put in
/// the mask before it. The app and its state as that leaves them, or
/// nothing where the runtime cannot be had at all.
fn a_subject_added_and_declined(
    name: &str,
    more: &[&str],
) -> Option<(App, Rc<Shared>, crate::testing::Scratch)> {
    let (app, state, dir) = a_mask_with_no_models(name)?;
    for kind in more {
        app.invoke_add_shape((*kind).into(), "Add".into());
    }
    app.invoke_add_shape("Subject".into(), "Add".into());
    assert!(decline_every_offer(&app, &state) > 0, "offered");
    Some((app, state, dir))
}

/// The learned shapes of the edit asked for, as a draw would.
fn ask_learned(app: &App, state: &Rc<Shared>) {
    let mut st = state.borrow_mut();
    let st = &mut *st;
    let wants: Vec<_> = st
        .develop
        .edit
        .adjustments
        .iter()
        .flat_map(|a| {
            a.mask
                .components
                .iter()
                .enumerate()
                .filter(|(_, c)| c.shape.is_learned())
                .map(|(i, c)| ((a.id, i), c.shape.clone()))
        })
        .collect();
    ask_for(st, app, wants);
}

/// The learned shapes of the edit asked for as a draw would, and each
/// download offered for them declined, until nothing more is offered.
/// How many were.
fn decline_every_offer(app: &App, state: &Rc<Shared>) -> usize {
    let mut declined = 0;
    for _ in 0..4 {
        ask_learned(app, state);
        if !app.get_fetch_open() {
            break;
        }
        app.invoke_fetch_answered(false);
        declined += 1;
    }
    assert!(!app.get_fetch_open(), "offered for good");
    declined
}

/// Pressed again after a "Not now": the download is offered again,
/// since the button says one comes first, and declined again the
/// shape is taken back out as the first time.
#[test]
fn a_shape_pressed_again_after_a_decline_is_offered_again() {
    let Some((app, state, dir)) = a_subject_added_and_declined("subject-declined-again", &[])
    else {
        return;
    };
    show_missing(&state.borrow(), &app);
    assert!(app.global::<crate::MaskModels>().get_subject_missing());
    for _ in 0..2 {
        app.invoke_add_shape("Subject".into(), "Add".into());
        assert_eq!(
            state.borrow().develop.edit.adjustments[0]
                .mask
                .components
                .len(),
            1
        );
        assert!(decline_every_offer(&app, &state) > 0, "offered again");
        assert!(
            state.borrow().develop.edit.adjustments[0]
                .mask
                .components
                .is_empty()
        );
    }
    crate::testing::remove_scratch(state, &dir);
}

/// "+ Mask", then Subject, and the model's download declined: the
/// shape is not left to mask nothing. The mask stays, empty and under
/// its own name, as "+ Mask" left it.
#[test]
fn a_declined_download_takes_the_shape_just_added_back_out() {
    let Some((app, state, dir)) = a_subject_added_and_declined("subject-declined-fresh", &[])
    else {
        return;
    };
    {
        let st = state.borrow();
        let a = &st.develop.edit.adjustments;
        assert_eq!(a.len(), 1, "the mask stays");
        assert!(a[0].mask.components.is_empty());
        assert_eq!(a[0].name, placeholder_name(a[0].id));
        assert_eq!(st.develop.target, Some(0));
    }
    assert_eq!(
        app.get_status().as_str(),
        "without the model the shape is not added"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Subject added, and the lens offer answered before its own model's:
/// that answer is not the shape's, which still goes when its own
/// download is declined.
#[test]
fn another_offer_answered_first_leaves_the_shape_waiting_on_its_own() {
    let Some((app, state, dir)) = a_mask_with_no_models("subject-lens-first") else {
        return;
    };
    app.invoke_add_shape("Subject".into(), "Add".into());
    assert!(state.borrow().develop.fresh_learned.is_some());
    crate::panel::assets::offer_lenses(&mut state.borrow_mut(), &app, false);
    assert!(app.get_fetch_open(), "the lens offer");
    app.invoke_fetch_answered(false);
    assert!(
        state.borrow().develop.fresh_learned.is_some(),
        "still waits"
    );
    assert!(decline_every_offer(&app, &state) > 0, "offered");
    assert!(
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .is_empty()
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Into a mask that has a shape already: only the declined shape
/// goes, and the mask keeps its name and what it had.
#[test]
fn a_declined_download_leaves_the_mask_its_other_shapes() {
    let Some((app, state, dir)) =
        a_subject_added_and_declined("subject-declined-second", &["Luminance"])
    else {
        return;
    };
    {
        let st = state.borrow();
        let a = &st.develop.edit.adjustments;
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].mask.components.len(), 1);
        assert!(!a[0].mask.components[0].shape.is_learned());
        assert_eq!(a[0].name, format!("Luminance {}", a[0].id));
    }
    assert_eq!(
        app.get_status().as_str(),
        "without the model the shape is not added"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// A window on the Masks tab with a new mask chosen and no model in
/// the store, for a shape's button to be pressed in. Nothing where the
/// runtime cannot be had at all.
fn a_mask_with_no_models(name: &str) -> Option<(App, Rc<Shared>, crate::testing::Scratch)> {
    let dir = crate::testing::scratch_dir(name);
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    state.borrow_mut().develop.store = empty_store(&dir);
    if let Err(why) = greycard_ai::runtime::status() {
        greycard_ai::runtime::absent_in_test(why);
        crate::testing::remove_scratch(state, &dir);
        return None;
    }
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    Some((app, state, dir))
}

/// An Object's first pick with its model not downloaded, and the
/// download declined: the shape goes again as a Subject does, and the
/// picker is put down with it.
#[test]
fn a_declined_download_takes_an_object_just_picked_back_out() {
    let Some((app, state, dir)) = a_mask_with_no_models("object-declined") else {
        return;
    };
    app.invoke_add_shape("Object".into(), "Add".into());
    assert_eq!(app.get_placing(), "Object");
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_released();
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .len(),
        1
    );
    assert!(decline_every_offer(&app, &state) > 0, "offered");
    {
        let st = state.borrow();
        let a = &st.develop.edit.adjustments;
        assert_eq!(a.len(), 1, "the mask stays");
        assert!(a[0].mask.components.is_empty());
        assert_eq!(a[0].name, placeholder_name(a[0].id));
        assert!(st.develop.placing.is_none());
    }
    assert_eq!(app.get_placing(), "", "the picker is put down");
    assert_eq!(
        app.get_status().as_str(),
        "without the model the shape is not added"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// An Object's Model row: Large offers that model's download, once a
/// press whatever was answered before; declined, the Object is back at
/// Small with nothing for an undo to find; taken, it is asked of the
/// larger model once that is here, and back of the smaller by the row.
/// The next Object starts with the one last picked.
#[test]
fn an_objects_model_row_offers_the_larger_model_and_goes_back_if_declined() {
    use greycard_ai::{SAM, SAM_LARGE};
    let Some((app, state, dir)) = a_mask_with_no_models("object-large") else {
        return;
    };
    place(state.borrow().develop.store.as_ref().unwrap(), &SAM);
    let press = || {
        app.invoke_add_shape("Object".into(), "Add".into());
        app.invoke_place_pressed(300.0, 200.0, false);
        app.invoke_place_released();
    };
    let shape_at = |i: usize| {
        let st = state.borrow();
        st.develop.edit.adjustments[i].mask.components[0]
            .shape
            .clone()
    };
    let large_at = |i: usize| matches!(shape_at(i), Shape::Object { large: true, .. });
    press();
    assert_eq!(app.get_component_kind(), "Object");
    assert!(!app.get_object_large() && !large_at(0));
    ask_learned(&app, &state);
    assert!(!app.get_fetch_open(), "the smaller is here");

    // Not now, twice: each press offers it, and each leaves Small.
    for _ in 0..2 {
        app.invoke_object_model_picked(true);
        assert!(app.get_object_large() && large_at(0));
        ask_learned(&app, &state);
        assert!(app.get_fetch_open(), "offered");
        let offered = state.borrow().sheets.fetch;
        assert_eq!(offered, Some(crate::Fetch::Model(&SAM_LARGE)));
        app.invoke_fetch_answered(false);
        assert!(!app.get_object_large() && !large_at(0), "back at Small");
        assert_eq!(app.get_status(), "the Object stays with the small model");
        ask_learned(&app, &state);
        assert!(!app.get_fetch_open(), "and not offered again by itself");
    }

    // Download: sent, and asked of it once it is here.
    app.invoke_object_model_picked(true);
    ask_learned(&app, &state);
    app.invoke_fetch_answered(true);
    assert_eq!(state.borrow().sheets.models.sent, vec![SAM_LARGE.id]);
    assert!(large_at(0), "waits for it");
    place(state.borrow().develop.store.as_ref().unwrap(), &SAM_LARGE);
    crate::panel::deliver::deliver(&app, Outcome::Fetched { model: &SAM_LARGE });
    ask_learned(&app, &state);
    let asked = |i: usize| {
        let st = state.borrow();
        let id = st.develop.edit.adjustments[i].id;
        st.develop.asked.get(&(id, 0)).cloned()
    };
    assert_eq!(asked(0), Some(shape_at(0)));
    assert!(large_at(0) && !app.get_fetch_open());

    // The next Object starts there; Small again, and the first keeps its
    // own.
    app.invoke_new_mask();
    press();
    assert!(large_at(1) && app.get_object_large());
    app.invoke_object_model_picked(false);
    assert!(large_at(0) && !large_at(1));
    ask_learned(&app, &state);
    assert_eq!(asked(1), Some(shape_at(1)));
    crate::testing::remove_scratch(state, &dir);
}

/// What is under Advanced options is folded away for a mask that uses
/// none of it, and shown for one that does.
#[test]
fn advanced_options_open_for_a_mask_that_uses_them() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    assert!(!app.get_mask_advanced());
    let show = |f: &dyn Fn(&mut greycard_edit::mask::Mask)| {
        app.set_mask_advanced(false);
        let mut st = state.borrow_mut();
        let mask = &mut st.develop.edit.adjustments[0].mask;
        (mask.shift, mask.levels, mask.gaps) = (0.0, greycard_edit::mask::LEVEL, 0.0);
        f(mask);
        crate::panel::edit::show_edit(&st, &st.develop.edit, &app, st.develop.target);
        app.get_mask_advanced()
    };
    assert!(!show(&|_| {}));
    assert!(!show(&|m| m.refine = 0.5), "Refine edge is above it");
    assert!(show(&|m| m.shift = -0.002));
    assert!(show(&|m| m.levels = [0.0, 0.8]));
    assert!(show(&|m| m.gaps = 0.002));
}

/// A right press on an object takes away where it is, and a hand that
/// moves in it does not make it a box; a left press that travels still
/// does, before it and after it.
#[test]
fn a_right_press_that_travels_stays_a_pick_that_takes_away() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Object".into(), "Add".into());
    let object = || {
        let st = state.borrow();
        let shape = &st.develop.edit.adjustments[0].mask.components[0].shape;
        let Shape::Object { picks, boxes, .. } = shape else {
            panic!("{shape:?}")
        };
        let positive: Vec<bool> = picks.iter().map(|p| p.positive).collect();
        (positive, boxes.len())
    };
    let drag = |right: bool| {
        app.invoke_place_pressed(300.0, 200.0, right);
        app.invoke_place_dragged(380.0, 260.0);
        app.invoke_place_dragged(420.0, 300.0);
        app.invoke_place_released();
    };
    // As the shape's first press, and into a shape already there.
    drag(true);
    assert_eq!(object(), (vec![false], 0), "the first press");
    drag(false);
    assert_eq!(object(), (vec![false], 1), "a left press is a box");
    drag(true);
    assert_eq!(object(), (vec![false, false], 1), "a later right press");
    drag(false);
    assert_eq!(object(), (vec![false, false], 2), "and a box again");
}

/// Landscape and People ask for their download before any shape is
/// made: declined, the mask is as it was, with nothing in it.
#[test]
fn a_declined_landscape_or_people_adds_no_shape() {
    for kind in ["Landscape", "People"] {
        let Some((app, state, dir)) = a_mask_with_no_models("found-declined") else {
            return;
        };
        if kind == "Landscape" {
            app.invoke_find_landscape("Add".into());
        } else {
            app.invoke_add_part("Lips".into(), "Add".into());
        }
        assert!(app.get_fetch_open(), "{kind}: offered");
        app.invoke_fetch_answered(false);
        assert_eq!(decline_every_offer(&app, &state), 0, "{kind}: once");
        let st = state.borrow();
        let a = &st.develop.edit.adjustments;
        assert_eq!(a.len(), 1, "{kind}: the mask stays");
        assert!(a[0].mask.components.is_empty(), "{kind}");
        assert_eq!(a[0].name, placeholder_name(a[0].id), "{kind}");
        drop(st);
        crate::testing::remove_scratch(state, &dir);
    }
}

/// Subject added, its download declined, then Undo: the shape does not
/// come back. It was never a step of the edit's history, however long
/// the question stood.
#[test]
fn an_undo_after_a_declined_download_does_not_bring_the_shape_back() {
    let dir = crate::testing::scratch_dir("subject-declined-undo");
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().develop.store = empty_store(&dir);
    if let Err(why) = greycard_ai::runtime::status() {
        greycard_ai::runtime::absent_in_test(why);
        crate::testing::remove_scratch(state, &dir);
        return;
    }
    // The save timer's rest.
    let rest = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
        slint::platform::update_timers_and_animations();
    };
    // A learned shape in the edit's recorded state, and in the panel's.
    let recorded = |state: &Rc<Shared>| {
        state.borrow().sidecars[0]
            .current()
            .adjustments
            .iter()
            .flat_map(|a| &a.mask.components)
            .any(|c| c.shape.is_learned())
    };
    let learned = |state: &Rc<Shared>| {
        let in_panel = state
            .borrow()
            .develop
            .edit
            .adjustments
            .iter()
            .flat_map(|a| &a.mask.components)
            .any(|c| c.shape.is_learned());
        in_panel || recorded(state)
    };
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    rest();
    app.invoke_add_shape("Subject".into(), "Add".into());
    // Each question left standing past the save's rest before its
    // "Not now".
    let mut asked = 0;
    for _ in 0..4 {
        ask_learned(&app, &state);
        if !app.get_fetch_open() {
            break;
        }
        rest();
        assert!(!recorded(&state), "no step while the question stands");
        app.invoke_fetch_answered(false);
        asked += 1;
    }
    assert!(asked > 0, "offered");
    rest();
    assert!(!learned(&state), "declined");
    app.invoke_undo();
    rest();
    assert!(!learned(&state), "undone");
    app.invoke_redo();
    rest();
    assert!(!learned(&state), "redone");
    crate::testing::remove_scratch(state, &dir);
}

/// Show mask follows the chosen mask's edit, as Lightroom's overlay
/// does, and the toggle is the one thing that says whether the red is
/// up. A mask with no edit shows; a look slider moved turns the toggle
/// off; the slider put back, no edit again, turns it on. Thrown by hand
/// (the toggle, or its key) it stands until the next such move.
#[test]
fn show_mask_follows_whether_the_mask_has_an_edit() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    let shown = || shown_mask(&app, state.borrow().develop.target);
    // The frame loop's turn, once the tool is down.
    let down = || tool_down(&mut state.borrow_mut(), &app);
    let by_hand = |on: bool| {
        app.set_show_mask(on);
        app.invoke_show_mask_toggled();
        app.invoke_view_changed();
    };

    // A new mask has no edit: on, and its shape leaves it on.
    assert!(!app.get_show_mask());
    app.invoke_new_mask();
    assert!(app.get_show_mask(), "no edit: on");
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_stop_placing();
    down();
    assert!(app.get_show_mask());
    assert_eq!(shown(), Some(0));

    // By hand it goes off and stays off, with no edit still.
    by_hand(false);
    down();
    assert!(!app.get_show_mask(), "the toggle is the last word");
    assert_eq!(shown(), None);
    by_hand(true);
    assert_eq!(shown(), Some(0));

    // A shape placed with a tool: the red the tool put up stays.
    app.invoke_add_shape("Radial".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_dragged(380.0, 260.0);
    app.invoke_place_released();
    down();
    assert!(app.get_show_mask(), "no edit yet: it stays");

    // A look slider moved: off. Put back: on again.
    app.set_exposure(0.5);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "an edit to see");
    app.set_exposure(0.0);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "no edit again");
    assert_eq!(shown(), Some(0));

    // On by hand over an edit, the next move hides it again; off by
    // hand with no edit, the next edit and its reset turn it on.
    app.set_exposure(0.5);
    app.invoke_view_changed();
    by_hand(true);
    app.set_exposure(0.6);
    app.invoke_view_changed();
    assert!(!app.get_show_mask(), "every move over an edit hides it");
    app.set_exposure(0.0);
    app.invoke_view_changed();
    by_hand(false);
    app.set_exposure(0.3);
    app.invoke_view_changed();
    app.set_exposure(0.0);
    app.invoke_view_changed();
    assert!(app.get_show_mask(), "back to no edit: on");

    // With an edit in the mask, a tool put down gives the toggle back
    // as it was.
    app.set_exposure(0.5);
    app.invoke_view_changed();
    app.invoke_add_shape("Radial".into(), "Add".into());
    assert!(app.get_show_mask(), "a tool in hand shows the mask");
    app.invoke_stop_placing();
    down();
    assert!(!app.get_show_mask(), "an edit: the toggle as it was");

    // Another mask chosen: one with no edit shows, one with an edit
    // leaves the toggle as it is.
    app.invoke_new_mask();
    assert!(app.get_show_mask(), "the new one has no edit");
    app.invoke_target_changed(1);
    assert!(app.get_show_mask(), "an edit: left as it was");
    by_hand(false);
    app.invoke_target_changed(2);
    assert!(app.get_show_mask(), "no edit: on");
}

/// A shape's row under the pointer shows that shape alone, added
/// and whole, whether Show mask is on or off; the pointer gone, the
/// view shows what it showed before.
#[test]
fn pointing_at_a_shapes_row_shows_that_shape_alone() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_stop_placing();
    app.invoke_add_shape("Luminance".into(), "Subtract".into());
    app.invoke_stop_placing();
    let (edit, target) = {
        let st = state.borrow();
        (
            read_edit(&app, &st.develop.edit, st.develop.target),
            st.develop.target,
        )
    };
    assert_eq!(target, Some(0));
    let shapes = &edit.adjustments[0].mask.components;
    assert_eq!(shapes.len(), 2);
    assert_eq!(shapes[1].mode, Mode::Subtract);
    // What the frame loop paints: the lit shape, else the mask shown.
    let painted =
        |locals: &mut Vec<Local>| lit_shape(&app, target, locals).or(shown_mask(&app, target));
    let baked = || {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        bake_locals(
            &edit,
            &mut st.develop.rasters,
            &mut st.develop.learned,
            1.5,
            None,
        )
        .0
    };
    for show in [false, true] {
        app.set_show_mask(show);
        app.set_shape_lit(1);
        let mut locals = baked();
        assert_eq!(painted(&mut locals), Some(1), "Show mask {show}");
        let alone = &locals[1];
        assert_eq!(alone.mask.components.len(), 1);
        assert_eq!(alone.mask.components[0].shape, shapes[1].shape);
        assert_eq!(alone.mask.components[0].mode, Mode::Add);
        assert_eq!(alone.opacity, 1.0);
        app.set_shape_lit(-1);
        let mut locals = baked();
        assert_eq!(
            painted(&mut locals),
            show.then_some(0),
            "left, Show mask {show}"
        );
        assert_eq!(locals.len(), 1, "nothing added once left");
    }
}

/// The Depth model's fetch declined: as a Sky's model declined, it
/// is not offered again this session, the status line keeps the
/// decline's word, and the shape waits, neither failed nor asked of
/// the worker.
#[test]
fn a_declined_depth_fetch_waits_as_a_declined_sky_does() {
    let dir = crate::testing::scratch_dir("depth-fetch-declined");
    let sky = Shape::of_kind("Sky");
    let (app, state, keys, _worker) = masks_asked(empty_store(&dir), &[Shape::DEPTH, sky.clone()]);
    if let Err(why) = greycard_ai::runtime::status() {
        greycard_ai::runtime::absent_in_test(why);
        crate::testing::remove_scratch(state, &dir);
        return;
    }
    // The Depth model offered first, declined; then each model the
    // Sky is offered, declined, until nothing more is offered.
    assert_eq!(
        state.borrow().sheets.fetch,
        Some(crate::Fetch::Model(&greycard_ai::DEPTH))
    );
    for _ in 0..4 {
        if !app.get_fetch_open() {
            break;
        }
        app.invoke_fetch_answered(false);
        let mut st = state.borrow_mut();
        let st = &mut *st;
        ask_for(
            st,
            &app,
            vec![(keys[0], Shape::DEPTH), (keys[1], sky.clone())],
        );
    }
    assert!(!app.get_fetch_open(), "offered for good");
    let said = app.get_status();
    assert_eq!(said.as_str(), "without the model the shape masks nothing");
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        assert!(st.sheets.declined.contains(&greycard_ai::DEPTH.id));
        // Drawn again: neither offered, nothing fetched, nothing said.
        ask_for(
            st,
            &app,
            vec![(keys[0], Shape::DEPTH), (keys[1], sky.clone())],
        );
        assert!(st.sheets.fetch.is_none());
        assert!(st.sheets.models.sent.is_empty(), "nothing fetched");
        assert_eq!(app.get_status(), said, "the decline's word stands");
        for (key, shape) in [(keys[0], Shape::DEPTH), (keys[1], sky.clone())] {
            let name = shape.name();
            assert_eq!(step_now(st, &shape), Some(Step::Wait), "{name}");
            assert!(!st.develop.masks_failed.contains_key(&key), "{name}");
            assert!(!st.develop.asked.contains_key(&key), "{name}");
        }
    }
    crate::testing::remove_scratch(state, &dir);
}

/// With no store to keep models in, a Depth shape is offered its
/// model as any learned mask is, the sheet saying so; nothing failed.
#[test]
fn a_depth_shape_with_no_store_is_offered_its_model() {
    let (app, state, keys, _worker) = masks_asked(None, &[Shape::DEPTH]);
    if let Err(why) = greycard_ai::runtime::status() {
        greycard_ai::runtime::absent_in_test(why);
        return;
    }
    let st = state.borrow();
    assert_eq!(
        st.sheets.fetch,
        Some(crate::Fetch::Model(&greycard_ai::DEPTH))
    );
    assert!(app.get_fetch_text().contains("no cache folder"));
    assert!(!st.develop.masks_failed.contains_key(&keys[0]));
    assert!(!st.develop.asked.contains_key(&keys[0]));
    assert!(!app.get_status().contains("not downloaded"));
}

/// The Depth model in the store and ONNX Runtime off where Microsoft's
/// CPU-only one can be fetched: that is offered first, as for any
/// learned mask, and the map is not asked for meanwhile.
#[test]
fn a_depth_shape_offers_the_cpu_runtime_first() {
    use greycard_ai::runtime::Unavailable;
    let dir = crate::testing::scratch_dir("depth-runtime-first");
    let store = empty_store(&dir);
    place(store.as_ref().unwrap(), &greycard_ai::DEPTH);
    let why: &'static Unavailable = Box::leak(Box::new(Unavailable::Fetchable {
        missing: vec!["AVX2"],
        name: None,
        runtime: &greycard_ai::registry::ONNXRUNTIME_CPU_LINUX_X64,
    }));
    crate::panel::assets::set_runtime_by_test(Some(why));
    let (app, state, keys, _worker) = masks_asked(store, &[Shape::DEPTH]);
    crate::panel::assets::set_runtime_by_test(None);
    {
        let st = state.borrow();
        assert!(app.get_fetch_open());
        assert!(
            matches!(
                st.sheets.fetch,
                Some(crate::Fetch::Runtime(
                    _,
                    crate::panel::assets::AfterRuntime::Nothing
                ))
            ),
            "{:?}",
            st.sheets.fetch
        );
        assert!(!st.develop.asked.contains_key(&keys[0]), "not asked yet");
        assert!(!st.develop.masks_failed.contains_key(&keys[0]));
    }
    crate::testing::remove_scratch(state, &dir);
}

/// A Depth map the worker failed is not asked for again at the next
/// draw, only after a develop lands, and then each time only while its
/// tries last: once they are spent it is not asked again this open,
/// and its rows say so.
#[test]
fn a_failed_depth_ask_is_sent_again_only_while_its_tries_last() {
    let dir = crate::testing::scratch_dir("depth-tries");
    let store = empty_store(&dir);
    place(store.as_ref().unwrap(), &greycard_ai::DEPTH);
    let (app, state, keys, _worker) = masks_asked(store, &[Shape::DEPTH]);
    let key = keys[0];
    if let Err(why) = greycard_ai::runtime::status() {
        // Without ONNX Runtime the CPU runtime may be offered first,
        // or the map asked and failed alike; either way not this test.
        greycard_ai::runtime::absent_in_test(why);
        crate::testing::remove_scratch(state, &dir);
        return;
    }
    let fail = || {
        crate::panel::deliver::deliver(
            &app,
            Outcome::MaskFailed {
                key,
                message: "the frame's picture for its depth: unreadable".into(),
            },
        );
    };
    let wants = || vec![(key, Shape::DEPTH)];
    assert_eq!(state.borrow().develop.asked.get(&key), Some(&Shape::DEPTH));
    for tried in 1..=MASK_TRIES {
        fail();
        let mut st = state.borrow_mut();
        let st = &mut *st;
        assert!(st.develop.masks_failed.contains_key(&key), "try {tried}");
        // The next draw, no develop landed: not sent again.
        ask_for(st, &app, wants());
        assert!(st.develop.masks_failed.contains_key(&key), "try {tried}");
        // A develop landed: asked again, and sent at the next draw.
        failed_ask_again(st);
        assert!(!st.develop.asked.contains_key(&key), "try {tried}");
        ask_for(st, &app, wants());
        assert_eq!(st.develop.asked.get(&key), Some(&Shape::DEPTH));
    }
    // The last try failed too: spent, not asked again, flagged.
    fail();
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        failed_ask_again(st);
        assert!(st.develop.masks_failed.contains_key(&key), "not again");
        assert_eq!(st.develop.asked.get(&key), Some(&Shape::DEPTH));
        assert!(failed_for_good(st, key, &Shape::DEPTH));
    }
    crate::testing::remove_scratch(state, &dir);
}

/// A shape's Invert button says its words while the pointer is on it,
/// and no longer once the pointer has left after a click: the click
/// gives the button the keys, and the tip stayed up for them.
#[test]
fn the_invert_tip_goes_with_the_pointer_after_a_click() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::WindowEvent;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    crate::testing::settle(&app);
    let tips = || ElementHandle::find_by_element_id(&app, "AdjustmentsSection::tip-text").count();
    assert_eq!(tips(), 0, "no tip before the pointer comes");

    let (at, size) = crate::testing::by_id(&app, "AdjustmentsSection::invert-button");
    let on = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    click(&app, on.x, on.y);
    assert!(state.borrow().develop.edit.adjustments[0].mask.components[0].invert);
    assert_eq!(tips(), 1, "the tip under the pointer");

    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(on.x - 200.0, on.y),
    });
    crate::testing::settle(&app);
    assert_eq!(
        tips(),
        0,
        "gone with the pointer, the keys still on the button"
    );
}

/// A text field keeps what the window's own had: a right click offers
/// cut, copy and paste, and while it has the keys and holds words a
/// cross at its end empties it, the keys still its own.
#[test]
fn a_text_field_has_its_menu_and_its_cross() {
    use slint::platform::{Key, PointerEventButton};
    const NAME: &str = "AdjustmentsSection::name-field";
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1200.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            name: "Mask 1".into(),
            ..Default::default()
        });
        st.develop.target = Some(0);
        show_names(&st.develop.edit, &app);
    }
    app.set_panel_tab("Masks".into());
    app.set_target(1);
    crate::testing::settle(&app);
    let (at, size) = crate::testing::by_id(&app, NAME);
    let middle = (at.x + size.width / 2.0, at.y + size.height / 2.0);

    // The menu, on a right click.
    click(&app, middle.0, middle.1);
    crate::testing::settle(&app);
    app.set_adjustment_name("Sky".into());
    const ITEMS: [&str; 6] = ["Undo", "Redo", "Cut", "Copy", "Paste", "Select all"];
    let before = ITEMS.map(|item| crate::testing::count_menu_entries(&app, item));
    crate::testing::click_with(&app, PointerEventButton::Right, middle.0, middle.1);
    for (item, before) in ITEMS.iter().zip(before) {
        assert_eq!(
            crate::testing::count_menu_entries(&app, item),
            before + 1,
            "{item}"
        );
    }
    crate::testing::press(&app, Key::Escape);
    crate::testing::settle(&app);

    // The cross, at the field's end while it has the keys.
    click(&app, middle.0, middle.1);
    crate::testing::settle(&app);
    assert!(app.global::<crate::Typing>().get_boxes() > 0, "the keys");
    click(&app, at.x + size.width - 19.0, middle.1);
    crate::testing::settle(&app);
    assert_eq!(app.get_adjustment_name(), "", "the cross emptied it");
    crate::testing::type_text(&app, "Sea");
    assert_eq!(
        app.get_adjustment_name(),
        "Sea",
        "the keys are still its own"
    );
}

/// How long the window takes over one move of a slider inside a mask
/// of many brush strokes: the whole of `view_changed`, from the panel
/// read to the save's timer set going, each mask of `STROKES` strokes
/// of `POINTS` points. Two runs: one slider moved at every change (a
/// drag, keys, the wheel), and two sliders in turn (each change another
/// setting than the last), each `MOVES` times past `WARM`; and two
/// sliders four moves in turn, a hand going between them within the
/// rest. Not a check, a measure: ignored, and run by
/// hand, in release, single-threaded so the runs do not share the CPU:
///
/// cargo nextest run --release -p greycard-ui --run-ignored only \
///   -E 'test(a_move_in_a_mask_of_many_strokes_timed)' --no-capture
#[test]
#[ignore = "a measure, run by hand in release"]
fn a_move_in_a_mask_of_many_strokes_timed() {
    const STROKES: [usize; 4] = [10, 100, 1000, 3000];
    const POINTS: usize = 50;
    const WARM: usize = 20;
    const MOVES: usize = 200;

    let rest = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
        slint::platform::update_timers_and_animations();
    };
    // Median, 90th percentile, mean and max, in microseconds.
    let summary = |mut us: Vec<f64>| {
        us.sort_by(f64::total_cmp);
        let at = |q: f64| us[((us.len() - 1) as f64 * q).round() as usize];
        let mean = us.iter().sum::<f64>() / us.len() as f64;
        (at(0.5), at(0.9), mean, *us.last().unwrap())
    };
    println!(
        "{:>7} {:>11} {:>10} {:>10} {:>10} {:>10} {:>10}",
        "strokes", "run", "median µs", "p90 µs", "mean µs", "max µs", "rest µs"
    );
    for strokes in STROKES {
        let app = window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        app.invoke_target_changed(1);
        {
            let mut st = state.borrow_mut();
            let brush = Component {
                shape: Shape::Brush {
                    strokes: (0..strokes)
                        .map(|s| greycard_edit::brush::Stroke {
                            points: (0..POINTS)
                                .map(|p| {
                                    let t = (s * POINTS + p) as f32 * 0.618;
                                    [t.sin().abs(), t.cos().abs()]
                                })
                                .collect(),
                            radius: 0.02,
                            feather: 0.5,
                            flow: 1.0,
                            op: Default::default(),
                        })
                        .collect(),
                },
                ..Component::default()
            };
            st.develop.edit.adjustments[0].mask.components = vec![brush];
        }
        // The mask recorded with its strokes, as a painted mask is.
        app.set_exposure(0.05);
        app.invoke_view_changed();
        rest();
        assert_eq!(
            state.borrow().develop.edit.adjustments[0]
                .mask
                .components
                .len(),
            1
        );
        let mut value = 0.1f32;
        let mut timed = |two: bool, warm: usize, moves: usize| {
            let mut us = Vec::with_capacity(moves);
            for i in 0..warm + moves {
                value += 0.001;
                if two && i % 2 == 1 {
                    app.set_contrast(value);
                } else {
                    app.set_exposure(value);
                }
                let at = std::time::Instant::now();
                app.invoke_view_changed();
                let took = at.elapsed().as_secs_f64() * 1e6;
                if i >= warm {
                    us.push(took);
                }
            }
            // The step the rest records, after the run.
            let at = std::time::Instant::now();
            rest();
            (summary(us), at.elapsed().as_secs_f64() * 1e6)
        };
        for (name, two, warm, moves) in [
            // First, on a short history, as a hand coming to the mask.
            ("four turns", true, 0, 4),
            ("one slider", false, WARM, MOVES),
            ("two sliders", true, WARM, MOVES),
        ] {
            let ((median, p90, mean, max), rested) = timed(two, warm, moves);
            println!(
                "{strokes:>7} {name:>11} {median:>10.1} {p90:>10.1} {mean:>10.1} {max:>10.1} {rested:>10.1}"
            );
        }
        let st = state.borrow();
        let line = &st.sidecars[0];
        let last = line.current().adjustments[0].mask.components.len();
        assert_eq!(last, 1, "the strokes are in the recorded state");
    }
}

/// A radial's handles on the picture: a feather handle dragged out
/// sets the feather, and a turn handle dragged round turns the ellipse
/// and keeps its radii. The panel's Feather slider follows.
#[test]
fn a_radials_feather_and_turn_handles_drag_on_the_picture() {
    let run = |shape: Shape, h: usize, (dx, dy): (f32, f32)| {
        let (app, state, _worker, base) = body_setup(shape.clone());
        let pts: Vec<Pt> = shape
            .handles()
            .into_iter()
            .map(|(u, v)| {
                let (x, y) = source_to_view(&state.borrow(), &app, u, v);
                Pt { x, y }
            })
            .collect();
        app.set_mask_handles(ModelRc::new(VecModel::from(pts)));
        let (u, v) = shape.handles()[h];
        let at = shown_at(&app, &state, base, u, v);
        crate::testing::drag(
            &app,
            &[
                at,
                (at.0 + dx / 2.0, at.1 + dy / 2.0),
                (at.0 + dx, at.1 + dy),
            ],
        );
        (the_shape(&state), app)
    };
    let Shape::Radial { feather: was, .. } = a_radial(0.2, 0.1) else {
        panic!()
    };
    // The +x feather handle out toward the edge: less fade.
    let (shape, app) = run(a_radial(0.2, 0.1), 5, (25.0, 0.0));
    let Shape::Radial {
        feather, radius, ..
    } = shape
    else {
        panic!("{shape:?}")
    };
    assert!(feather < was, "{feather} after {was}");
    // And as a frame reads the edit back from the panel: the Feather
    // slider moved with it, so the next frame does not undo the drag.
    assert!(
        (app.get_mask_feather() - feather).abs() < 1e-6,
        "the slider"
    );
    assert_eq!(radius, [0.2, 0.1], "the radii kept");
    // The +x turn handle down: turned, the radii kept.
    let (shape, _app) = run(a_radial(0.2, 0.1), 9, (0.0, 80.0));
    let Shape::Radial { angle, radius, .. } = shape else {
        panic!("{shape:?}")
    };
    assert!(angle > 5.0 && angle < 90.0, "{angle}");
    assert_eq!(radius, [0.2, 0.1]);
}

/// At no feather and at full feather the dots stand clear of the axis
/// ends and the center, so a press on each handle drags that handle.
#[test]
fn feather_dots_can_be_grabbed_at_both_extremes() {
    // The shape after handle `h`, pressed where it is drawn, goes `dx`
    // pixels along the +x axis.
    let run = |feather: f32, h: usize, dx: f32| {
        let mut shape = a_radial(0.2, 0.2);
        if let Shape::Radial { feather: f, .. } = &mut shape {
            *f = feather;
        }
        let (app, state, _worker, base) = body_setup(shape);
        app.set_mask_feather(feather);
        {
            let st = state.borrow();
            show_shape(&st, &app, &st.develop.edit);
        }
        crate::testing::settle(&app);
        let pt = app.get_mask_handles().row_data(h).expect("the handle");
        let at = (base.x + pt.x, base.y + pt.y);
        crate::testing::drag(&app, &[at, (at.0 + dx / 2.0, at.1), (at.0 + dx, at.1)]);
        let Shape::Radial {
            center,
            radius,
            feather,
            ..
        } = the_shape(&state)
        else {
            panic!("a radial")
        };
        (center, radius, feather)
    };
    let (center, radius) = ([0.5, 0.375], [0.2, 0.2]);
    // Radii of 80 pixels: 8 pixels are a tenth of the feather.
    let (c, r, f) = run(0.0, 5, -8.0);
    assert_eq!((c, r), (center, radius), "the dot at no feather");
    assert!((f - 0.1).abs() < 0.01, "no jump at the press: {f}");
    let (c, r, f) = run(1.0, 5, 8.0);
    assert_eq!((c, r), (center, radius), "the dot at full feather");
    assert!((f - 0.9).abs() < 0.01, "no jump at the press: {f}");
    // In past the center there is no more feather to give.
    assert_eq!(run(1.0, 5, -8.0).2, 1.0);

    let (c, r, f) = run(0.0, 1, 8.0);
    assert_eq!((c, f), (center, 0.0), "the axis end at no feather");
    assert!(r[0] > 0.21, "{r:?}");
    let (c, r, f) = run(1.0, 0, 8.0);
    assert_eq!((r, f), (radius, 1.0), "the center at full feather");
    assert!(c[0] > 0.51, "{c:?}");
}

/// On an axis too short for both gaps a dot sits halfway along it, and
/// between the extremes it stays on the fade's inner edge.
#[test]
fn feather_dots_stay_on_their_axes() {
    let dots = |length: f32, inner: f32| {
        let pt = |x: f32, y: f32| Pt { x, y };
        let ring = |r: f32| [pt(r, 0.0), pt(-r, 0.0), pt(0.0, r), pt(0.0, -r)];
        let mut all = vec![pt(0.0, 0.0)];
        all.extend(ring(length));
        all.extend(ring(length * inner));
        all.extend(ring(length * 1.2));
        space_feather_dots(&mut all);
        [all[5].x, all[6].x, all[7].y, all[8].y]
    };
    assert_eq!(dots(100.0, 0.5), [50.0, -50.0, 50.0, -50.0]);
    assert_eq!(dots(100.0, 1.0), [80.0, -80.0, 80.0, -80.0]);
    assert_eq!(dots(100.0, 0.0), [20.0, -20.0, 20.0, -20.0]);
    assert_eq!(dots(30.0, 1.0), [15.0, -15.0, 15.0, -15.0]);
    assert_eq!(dots(0.0, 1.0), [0.0, 0.0, 0.0, 0.0]);
}

/// A radial's Feather moved on the panel and then a handle dragged:
/// the feather is the slider's, on the panel and in the shape, not the
/// one the last save held.
#[test]
fn a_feather_set_on_the_panel_survives_a_handle_drag() {
    let (app, state, _worker, _base) = body_setup(a_radial(0.1, 0.1));
    app.set_mask_feather(0.9);
    app.invoke_mask_grabbed(0, false);
    app.invoke_mask_dragged(0, 20.0, 10.0, false, false);
    assert!((app.get_mask_feather() - 0.9).abs() < 1e-6, "on the panel");
    app.invoke_mask_dropped();
    let Shape::Radial { feather, .. } = the_shape(&state) else {
        panic!("a radial");
    };
    assert!((feather - 0.9).abs() < 1e-6, "{feather}");
}

/// A linear's turn handle on the picture, past its far end: dragged
/// round, it turns the gradient about its middle and keeps its width.
/// An end dragged off the axis moves along it alone, the other end
/// held.
#[test]
fn a_linears_turn_handle_turns_it_and_an_end_holds_the_other() {
    let line = Shape::Linear {
        from: [0.4, 0.5],
        to: [0.6, 0.5],
        curvature: 0.0,
    };
    let run = |h: usize, (dx, dy): (f32, f32)| {
        let (app, state, _worker, base) = body_setup(line.clone());
        let pts: Vec<Pt> = line
            .handles()
            .into_iter()
            .map(|(u, v)| {
                let (x, y) = source_to_view(&state.borrow(), &app, u, v);
                Pt { x, y }
            })
            .collect();
        assert_eq!(pts.len(), 4, "the middle, the two ends and the turn");
        app.set_mask_handles(ModelRc::new(VecModel::from(pts)));
        let (u, v) = line.handles()[h];
        let at = shown_at(&app, &state, base, u, v);
        crate::testing::drag(
            &app,
            &[
                at,
                (at.0 + dx / 2.0, at.1 + dy / 2.0),
                (at.0 + dx, at.1 + dy),
            ],
        );
        the_shape(&state)
    };
    let len = |f: [f32; 2], t: [f32; 2]| (t[0] - f[0]).hypot(t[1] - f[1]);
    let Shape::Linear { from, to, .. } = run(3, (0.0, 80.0)) else {
        panic!("a linear")
    };
    assert!(to[1] > 0.5 + 1e-3, "turned toward the pointer: {to:?}");
    assert!((len(from, to) - 0.2).abs() < 1e-4, "the width kept");
    let mid = ((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    assert!(
        (mid.0 - 0.5).abs() < 1e-4 && (mid.1 - 0.5).abs() < 1e-4,
        "{mid:?}"
    );
    let Shape::Linear { from, to, .. } = run(2, (30.0, 40.0)) else {
        panic!("a linear")
    };
    assert_eq!(from, [0.4, 0.5], "the far end held");
    assert!(to[0] > 0.6 && (to[1] - 0.5).abs() < 1e-5, "{to:?}");
}

/// Alt on an end's drag spreads the gradient about its middle, and so
/// does Ctrl+Alt, for the desktops that keep Alt and a drag to
/// themselves.
#[test]
fn ctrl_alt_spreads_a_linear_as_alt_does() {
    use slint::platform::{Key, WindowEvent};
    let line = Shape::Linear {
        from: [0.4, 0.5],
        to: [0.6, 0.5],
        curvature: 0.0,
    };
    let run = |keys: &[Key]| {
        let (app, state, _worker, base) = body_setup(line.clone());
        {
            let st = state.borrow();
            show_shape(&st, &app, &st.develop.edit);
        }
        crate::testing::settle(&app);
        let at = shown_at(&app, &state, base, 0.6, 0.5);
        for &key in keys {
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        }
        crate::testing::drag(&app, &[at, (at.0 + 10.0, at.1), (at.0 + 20.0, at.1)]);
        for &key in keys {
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        }
        let Shape::Linear { from, to, .. } = the_shape(&state) else {
            panic!("a linear")
        };
        (from[0], to[0])
    };
    // 20 pixels of a picture 400 wide.
    let near = |got: (f32, f32), want: (f32, f32)| {
        assert!(
            (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4,
            "{got:?} for {want:?}"
        );
    };
    near(run(&[]), (0.4, 0.65));
    near(run(&[Key::Alt]), (0.35, 0.65));
    near(run(&[Key::Control, Key::Alt]), (0.35, 0.65));
}

/// Delete on the Masks tab takes the chosen shape out alone, then,
/// on a mask with no shape, the mask. Off the Masks tab it asks to
/// delete the selected frames, as ever.
#[test]
fn delete_on_the_masks_tab_takes_out_the_chosen_shape() {
    use slint::platform::Key;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_add_shape("Luminance".into(), "Subtract".into());
    let modes = |state: &Rc<Shared>| -> Vec<Mode> {
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .iter()
            .map(|c| c.mode)
            .collect()
    };
    assert_eq!(modes(&state), [Mode::Add, Mode::Subtract]);
    app.invoke_component_changed(0);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::Delete);
    assert_eq!(modes(&state), [Mode::Subtract], "the chosen one alone");
    assert!(!app.get_delete_open());
    crate::testing::settle(&app);
    // Backspace is the Mac's delete key, and nobody's elsewhere.
    crate::testing::press(&app, Key::Backspace);
    if !cfg!(target_os = "macos") {
        assert_eq!(modes(&state), [Mode::Subtract], "Backspace off a Mac");
        crate::testing::press(&app, Key::Delete);
    }
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments.len(), 1, "the mask stays");
        assert!(st.develop.edit.adjustments[0].mask.components.is_empty());
    }
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::Delete);
    assert!(
        state.borrow().develop.edit.adjustments.is_empty(),
        "then the mask"
    );
    assert!(!app.get_delete_open());
    // Off the Masks tab, Delete leaves the chosen mask's shapes alone.
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.set_panel_tab("Develop".into());
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::Delete);
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .len(),
        1,
        "the Develop tab's Delete is not the mask's"
    );
}

/// Each ask of the frames' delete, by its kind, in place of the sheet
/// (which needs an index the window tests do not open).
fn delete_asks(app: &App) -> Rc<std::cell::RefCell<Vec<String>>> {
    let asks = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = asks.clone();
    app.on_delete_asked(move |kind| seen.borrow_mut().push(kind.to_string()));
    asks
}

/// Delete on the Masks tab with Global chosen does nothing, twice:
/// no mask goes, and the frames' delete is not asked, as it was once
/// Delete had taken out an empty mask and left Global chosen.
#[test]
fn delete_on_the_masks_tab_with_global_does_nothing() {
    use slint::platform::Key;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_new_mask();
    crate::testing::settle(&app);
    let asks = delete_asks(&app);
    // The empty mask goes, and Global is chosen.
    crate::testing::press(&app, Key::Delete);
    crate::testing::settle(&app);
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 1);
    assert_eq!(state.borrow().develop.target, None, "Global");
    for _ in 0..2 {
        crate::testing::press(&app, Key::Delete);
        crate::testing::settle(&app);
        assert!(asks.borrow().is_empty(), "not the frames' delete");
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments.len(), 1, "the mask stays");
        assert_eq!(st.develop.edit.adjustments[0].mask.components.len(), 1);
    }
}

/// With the right panel put away (F8), Delete takes nothing out of a
/// Masks tab out of sight: it is the frames' delete, which asks.
#[test]
fn delete_with_the_panel_away_leaves_the_masks() {
    use slint::platform::Key;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_component_changed(0);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::F8);
    crate::testing::settle(&app);
    assert!(app.get_right_hidden());
    let asks = delete_asks(&app);
    crate::testing::press(&app, Key::Delete);
    crate::testing::settle(&app);
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.adjustments.len(), 1, "the mask stays");
        assert_eq!(st.develop.edit.adjustments[0].mask.components.len(), 1);
    }
    assert_eq!(*asks.borrow(), ["selection"], "the frames' delete asks");
}

/// Off the Masks tab, Delete asks to delete the frames, a mask chosen
/// or not.
#[test]
fn delete_off_the_masks_tab_asks_for_the_frames() {
    use slint::platform::Key;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.set_panel_tab("Develop".into());
    crate::testing::settle(&app);
    let asks = delete_asks(&app);
    crate::testing::press(&app, Key::Delete);
    crate::testing::settle(&app);
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .len(),
        1
    );
    assert_eq!(*asks.borrow(), ["selection"], "the frames' delete asks");
}

/// Four masks, the last chosen and holding a shape, Show mask on: its
/// switch turns that mask off, and its overlay goes with it. A hover
/// on its row still lights it, and switching it back on brings both
/// back.
#[test]
fn a_chosen_mask_switched_off_leaves_show_mask() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.set_panel_tab("Masks".into());
    for _ in 0..4 {
        app.invoke_new_mask();
        crate::testing::settle(&app);
    }
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.set_show_mask(true);
    crate::testing::settle(&app);
    let target = state.borrow().develop.target;
    assert_eq!(target, Some(3));
    assert_eq!(shown_mask(&app, target), Some(3));
    let on = |state: &Rc<Shared>| -> Vec<bool> {
        state
            .borrow()
            .develop
            .edit
            .adjustments
            .iter()
            .map(|a| a.enabled)
            .collect()
    };
    app.invoke_adjustment_toggled(3);
    crate::testing::settle(&app);
    assert_eq!(on(&state), [true, true, true, false]);
    assert_eq!(shown_mask(&app, target), None, "an off mask is not painted");
    app.set_mask_lit(3);
    assert_eq!(
        shown_mask(&app, target),
        Some(3),
        "its row's hover still lights it"
    );
    app.set_mask_lit(-1);
    app.invoke_adjustment_toggled(3);
    crate::testing::settle(&app);
    assert_eq!(on(&state), [true; 4]);
    assert_eq!(shown_mask(&app, target), Some(3));
}

/// A mask switched off reads as off in the list: its name drawn
/// fainter than another mask's that is on and not chosen.
#[test]
fn an_off_masks_name_is_dimmed() {
    crate::testing::drawing_backend();
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 900.0));
    app.global::<crate::Theme>().set_name("Charcoal".into());
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_new_mask();
    let ink = |app: &App| -> u64 {
        for _ in 0..8 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
            crate::testing::settle(app);
        }
        // Row 0 is Global, always on: the first mask's row is keyed 1.
        let name = crate::testing::keyed(app, "AdjustmentsList::mask-item", 1)
            .and_then(|row| {
                row.query_descendants()
                    .match_id("AdjustmentsList::mask-name")
                    .find_first()
            })
            .expect("the first mask's name");
        let (at, size) = (name.absolute_position(), name.size());
        let shot = app.window().take_snapshot().expect("a drawing backend");
        let (w, px) = (shot.width() as usize, shot.as_bytes());
        let lum = |x: usize, y: usize| {
            let p = &px[(y * w + x) * 4..][..3];
            p.iter().map(|&v| u64::from(v)).sum::<u64>() / 3
        };
        let (x0, y0) = (at.x as usize, at.y as usize);
        let (x1, y1) = ((at.x + size.width) as usize, (at.y + size.height) as usize);
        let ground = lum(x0, y0);
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| lum(x, y).saturating_sub(ground))
            .sum()
    };
    assert_eq!(app.get_target(), 2, "the second chosen, the first not");
    let on = ink(&app);
    assert!(on > 0, "the name is drawn");
    app.invoke_adjustment_toggled(0);
    let off = ink(&app);
    assert!((off as f64) < 0.7 * on as f64, "off {off} against on {on}");
}

/// How each shape of the first mask joins, by row.
fn joins(state: &Rc<Shared>) -> Vec<(&'static str, Mode)> {
    state.borrow().develop.edit.adjustments[0]
        .mask
        .components
        .iter()
        .map(|c| (c.shape.name(), c.mode))
        .collect()
}

/// A mask of three shapes on a photo of two, on the Masks tab: a
/// radial drawn first, a Luminance and a Color, the Color chosen.
fn three_shapes() -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Luminance".into(), "Add".into());
    app.invoke_add_shape("Color".into(), "Add".into());
    rest();
    // A radial drawn first, as its release would leave it.
    {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments[0].mask.components.insert(
            0,
            Component {
                shape: Shape::Radial {
                    center: [0.4, 0.3],
                    radius: [0.1, 0.1],
                    angle: 0.0,
                    feather: 0.5,
                },
                ..Default::default()
            },
        );
        app.set_component(2);
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    }
    crate::testing::settle(&app);
    (app, state, worker)
}

/// The chosen mask's shapes are pinned over the picture, one each: a
/// radial at its center, a shape with no place of its own along the
/// top. A pin's press chooses its shape, and Delete then takes that
/// shape alone. No pins off the Masks tab or with a tool in hand.
#[test]
fn the_chosen_masks_shapes_are_pinned_over_the_picture() {
    let (app, state, _worker) = three_shapes();
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
    }
    let masks = app.global::<crate::MasksState>();
    let pins = || {
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
        masks.get_pins().iter().collect::<Vec<_>>()
    };
    let shown = pins();
    assert_eq!(
        shown.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
        ["Radial", "Luminance", "Color"]
    );
    assert_eq!(
        shown.iter().map(|p| p.icon).collect::<Vec<_>>(),
        [
            crate::PinIcon::Radial,
            crate::PinIcon::Luminance,
            crate::PinIcon::Color
        ]
    );
    assert_eq!(
        shown.iter().map(|p| p.index).collect::<Vec<_>>(),
        [0, 1, 2],
        "each pin says its shape's row"
    );
    assert_eq!(
        shown.iter().map(|p| p.chosen).collect::<Vec<_>>(),
        [false, false, true]
    );
    let center = match &state.borrow().develop.edit.adjustments[0].mask.components[0].shape {
        Shape::Radial { center, .. } => *center,
        other => panic!("not a radial: {other:?}"),
    };
    let at = source_to_view(&state.borrow(), &app, center[0], center[1]);
    assert!((shown[0].x - at.0).abs() < 0.5 && (shown[0].y - at.1).abs() < 0.5);
    assert!(shown[1].x < shown[2].x, "the placeless ones side by side");

    // The Luminance's pin, the second by row, pressed as a screen
    // reader would.
    crate::testing::settle(&app);
    let pin = crate::testing::all_by_id(&app, "Viewport::mask-pin")
        .into_iter()
        .nth(1)
        .expect("the Luminance's pin");
    pin.invoke_accessible_default_action();
    assert_eq!(app.get_component(), 1);
    assert!(pins()[1].chosen);
    crate::testing::settle(&app);
    crate::testing::press(&app, slint::platform::Key::Delete);
    assert_eq!(
        joins(&state).iter().map(|j| j.0).collect::<Vec<_>>(),
        ["Radial", "Color"],
        "the pinned shape alone"
    );
    assert_eq!(
        pins().iter().map(|p| p.index).collect::<Vec<_>>(),
        [0, 1],
        "the rows after it renumbered"
    );

    app.set_panel_tab("Develop".into());
    assert!(pins().is_empty(), "none off the Masks tab");
    app.set_panel_tab("Masks".into());
    assert_eq!(pins().len(), 2);
    app.invoke_add_shape("Linear".into(), "Add".into());
    assert!(pins().is_empty(), "none with a tool in hand");
}

/// The pins and the chosen shape's handles fade out when the pointer
/// leaves the picture's view, and back when it returns.
#[test]
fn the_pins_and_handles_show_only_with_the_pointer_over_the_view() {
    let (app, state, _worker) = three_shapes();
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
    }
    app.set_component(0);
    {
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
    }
    let shown = |id: &str| {
        crate::testing::all_by_id(&app, id)
            .iter()
            .filter(|e| e.size().width > 0.0)
            .count()
    };
    let masks = app.global::<crate::MasksState>();
    let settle = || {
        for _ in 0..4 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
            crate::testing::settle(&app);
        }
    };
    app.set_mask_handles(ModelRc::from(state.borrow().develop.mask_handles.clone()));
    settle();
    assert!(masks.get_pointer_in(), "shown where no pointer is told of");
    assert!(shown("Viewport::mask-pin") > 0);
    assert!(shown("Viewport::grip") > 0);
    let opacity = |app: &App| -> Vec<f32> {
        crate::testing::all_by_id(app, "Viewport::mask-pin")
            .iter()
            .chain(crate::testing::all_by_id(app, "Viewport::grip").iter())
            .map(|e| e.computed_opacity())
            .collect()
    };
    assert!(
        opacity(&app).iter().all(|&o| o > 0.99),
        "{:?}",
        opacity(&app)
    );
    masks.set_pointer_in(false);
    settle();
    assert!(
        opacity(&app).iter().all(|&o| o < 0.01),
        "{:?}",
        opacity(&app)
    );
    masks.set_pointer_in(true);
    settle();
    assert!(
        opacity(&app).iter().all(|&o| o > 0.99),
        "{:?}",
        opacity(&app)
    );
}

/// The brush is in hand while a brush is the chosen shape, with no
/// word on the status line and nothing to finish: choosing the brush's
/// row takes it up for more strokes into that brush, and another
/// shape, or another mask, puts it down.
#[test]
fn the_brush_is_in_hand_while_its_shape_is_chosen() {
    let (app, state, _worker) = three_shapes();
    {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments[0]
            .mask
            .components
            .push(Component {
                shape: Shape::Brush {
                    strokes: vec![stroke_from(&app, (0.2, 0.2))],
                },
                ..Default::default()
            });
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    }
    assert_eq!(app.get_placing(), "");
    app.set_status("".into());
    app.invoke_component_changed(3);
    assert_eq!(app.get_placing(), "Brush", "taken up by the choice");
    assert_eq!(app.get_status(), "", "and nothing said");
    {
        let st = state.borrow();
        let placing = st.develop.placing.as_ref().expect("in hand");
        assert_eq!(placing.component, Some(3), "for more strokes into it");
    }
    assert_eq!(joins(&state).len(), 4, "no brush added beside it");
    // Its pins stay, to choose another shape by.
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
    }
    {
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
    }
    assert_eq!(
        app.global::<crate::MasksState>().get_pins().iter().count(),
        4
    );
    app.invoke_component_changed(1);
    assert_eq!(app.get_placing(), "", "put down by another shape");
    assert!(state.borrow().develop.placing.is_none());
    app.invoke_component_changed(3);
    assert_eq!(app.get_placing(), "Brush");
    app.invoke_new_mask();
    assert_eq!(app.get_placing(), "", "and by another mask");
}

/// A learned shape's pin is at the middle of what its model found, and
/// follows the raster when the shape is made again, however the
/// allocator places the new one. A shape that is gone leaves nothing
/// cached behind.
#[test]
fn a_learned_shapes_pin_follows_its_raster() {
    let (app, state, _worker) = three_shapes();
    let id = {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
        let a = &mut st.develop.edit.adjustments[0];
        a.mask.components[0].shape = Shape::Subject {};
        a.id
    };
    // What the model found: one column, at the left or at the right.
    let found = |col: usize| {
        let mut data = vec![0u8; 16 * 12];
        for row in 0..12 {
            data[row * 16 + col] = 255;
        }
        Arc::new(Raster::from_data(0.75, 16, data))
    };
    let pin_x = |col: usize| {
        let mut st = state.borrow_mut();
        st.develop
            .learned
            .insert((id, 0), (Shape::Subject {}, found(col)));
        let st = &*st;
        show_shape(st, &app, &st.develop.edit);
        app.global::<crate::MasksState>()
            .get_pins()
            .row_data(0)
            .expect("the subject's pin")
            .x
    };
    let left = pin_x(1);
    let right = pin_x(14);
    assert!(
        right > left + 1.0,
        "made again, the pin moved: {left} then {right}"
    );
    assert_eq!(pins::cached(), 1);
    {
        let mut st = state.borrow_mut();
        st.develop.learned.clear();
        let st = &*st;
        show_shape(st, &app, &st.develop.edit);
    }
    assert_eq!(pins::cached(), 0, "nothing kept for a shape that is gone");
}

/// The chosen brush's pin sits where its first stroke began. A press
/// there paints, rather than choosing the brush it already is.
#[test]
fn the_chosen_brush_paints_over_its_own_pin() {
    let (app, state, _worker) = three_shapes();
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
        st.develop.edit.adjustments[0]
            .mask
            .components
            .push(Component {
                shape: Shape::Brush {
                    strokes: vec![stroke_from(&app, (0.5, 0.4))],
                },
                ..Default::default()
            });
        show_edit(&st, &st.develop.edit, &app, st.develop.target);
    }
    app.invoke_component_changed(3);
    assert_eq!(app.get_placing(), "Brush");
    {
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
    }
    crate::testing::settle(&app);
    let pin = app
        .global::<crate::MasksState>()
        .get_pins()
        .iter()
        .find(|p| p.index == 3)
        .expect("the brush's pin");
    assert!(pin.chosen);
    let strokes =
        |state: &Rc<Shared>| match &state.borrow().develop.edit.adjustments[0].mask.components[3]
            .shape
        {
            Shape::Brush { strokes } => strokes.len(),
            other => panic!("not a brush: {other:?}"),
        };
    let before = strokes(&state);
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport")
        .absolute_position();
    let (x, y) = (base.x + pin.x, base.y + pin.y);
    crate::testing::drag(&app, &[(x, y), (x + 6.0, y + 6.0)]);
    assert_eq!(app.get_component(), 3);
    assert_eq!(strokes(&state), before + 1, "the press painted");
}

/// The view numbers a shape's handles as `greycard_edit` does.
#[test]
fn the_view_numbers_handles_as_the_shapes_do() {
    use greycard_edit::mask::handles;
    let app = window(1);
    let view = app.global::<crate::MaskHandles>();
    let n = |v: usize| i32::try_from(v).unwrap();
    assert_eq!(view.get_linear_count(), n(handles::LINEAR_COUNT));
    assert_eq!(view.get_linear_turn(), n(handles::LINEAR_TURN));
    assert_eq!(view.get_radial_count(), n(handles::RADIAL_COUNT));
    assert_eq!(view.get_radial_ends(), n(*handles::RADIAL_ENDS.start()));
    assert_eq!(
        view.get_radial_feathers(),
        n(*handles::RADIAL_FEATHERS.start())
    );
    assert_eq!(view.get_radial_turns(), n(*handles::RADIAL_TURNS.start()));
    assert_eq!(*handles::RADIAL_TURNS.end() + 1, handles::RADIAL_COUNT);
}

/// A turn handle has no system cursor that says "turn", so the view
/// draws a curved arrow at the pointer over one, and only over one.
#[test]
fn a_turn_handle_draws_the_rotate_cursor() {
    use i_slint_backend_testing::ElementHandle;
    let (app, state, _worker) = three_shapes();
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (400, 300);
        st.develop.image_size = (400, 300);
        st.develop.zoom = 1.0;
        // Large enough that the turn handles sit clear of the axis ends.
        if let Shape::Radial { radius, .. } =
            &mut st.develop.edit.adjustments[0].mask.components[0].shape
        {
            *radius = [0.3, 0.3];
        }
    }
    app.set_component(0);
    {
        let st = state.borrow();
        show_shape(&st, &app, &st.develop.edit);
    }
    app.set_mask_handles(ModelRc::from(state.borrow().develop.mask_handles.clone()));
    crate::testing::settle(&app);
    let base = ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport")
        .absolute_position();
    let at = |n: usize| {
        let h = app.get_mask_handles().row_data(n).expect("the handle");
        slint::LogicalPosition::new(base.x + h.x, base.y + h.y)
    };
    let drawn = || ElementHandle::find_by_element_id(&app, "Viewport::turn-cursor").count();
    let hover = |p: slint::LogicalPosition| {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: p });
    };
    let turn = *greycard_edit::mask::handles::RADIAL_TURNS.start();
    hover(at(turn));
    assert_eq!(drawn(), 1, "over a turn handle");
    hover(at(*greycard_edit::mask::handles::RADIAL_ENDS.start()));
    assert_eq!(drawn(), 0, "not over an axis end");
}

/// A shape waits on its model while its mask is asked for and not
/// answered: not once it failed, not for a quiet ask, and not for
/// another shape asked at its place.
#[test]
fn a_shape_is_pending_while_its_mask_is_asked_and_unanswered() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    let subject = Shape::Subject {};
    let sky = Shape::Sky { picks: Vec::new() };
    assert!(!pending(&st, (1, 0), &subject), "not asked");
    assert!(!finding(&st));
    st.develop.asked.insert((1, 0), subject.clone());
    assert!(pending(&st, (1, 0), &subject));
    assert!(finding(&st));
    assert!(!pending(&st, (1, 1), &subject), "another place");
    assert!(!pending(&st, (1, 0), &sky), "another shape there");
    // Failed: its row's warning says so, not the ring.
    st.develop
        .masks_failed
        .insert((1, 0), (subject.clone(), None));
    assert!(!pending(&st, (1, 0), &subject));
    assert!(!finding(&st));
    st.develop.masks_failed.clear();
    // A quiet ask shows nothing.
    st.develop.quiet.insert((1, 0));
    assert!(!pending(&st, (1, 0), &subject));
    assert!(!finding(&st));
    st.develop.quiet.clear();
    assert!(pending(&st, (1, 0), &subject));
}

/// Every Depth shape waits while the frame's one map is asked for,
/// whichever shape asked and whatever its own window.
#[test]
fn every_depth_shape_is_pending_while_the_map_is_asked() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    let far = Shape::Depth {
        near: 0.6,
        far: 1.0,
        near_feather: 0.1,
        far_feather: 0.0,
    };
    assert!(!pending(&st, (2, 0), &far));
    st.develop.asked.insert((1, 0), Shape::DEPTH);
    assert!(pending(&st, (1, 0), &Shape::DEPTH));
    assert!(pending(&st, (2, 0), &far), "asked by another shape");
    assert!(!pending(&st, (2, 1), &Shape::Subject {}), "not a Depth");
    st.develop.masks_failed.insert((1, 0), (Shape::DEPTH, None));
    assert!(!pending(&st, (2, 0), &far), "the map failed");
}
