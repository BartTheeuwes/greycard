use greycard_edit::geometry::{Aspect, Crop};
use greycard_edit::{Adjustment, Demosaic, DisplayCurve, LocalWhite, WhiteBalance};
use slint::platform::WindowEvent;

use super::*;
use crate::AltView;
use crate::panel::edit::read_edit;
use crate::testing::{click, folder, header_reset, state_for, window};

/// A look with every section a mask has moved off a new mask's.
fn moved_look() -> Look {
    let mut look = Look::default();
    look.light.exposure = 0.8;
    look.light.tone.shadows = 0.3;
    look.curves.enabled = false;
    look.curves.parametric.lights = 0.2;
    look.mixer.hue[2] = 0.25;
    look.color.saturation = 0.3;
    look.grading.balance = 0.4;
    look.tint.amount = 0.3;
    look.white_balance = LocalWhite::Absolute {
        temperature: 4200.0,
        tint: 0.004,
    };
    look.detail.clarity = 0.2;
    look.grain.amount = -0.4;
    look
}

/// An edit with every section that has a header reset moved off a
/// new edit's, and nothing else.
fn moved() -> Edit {
    let mut e = Edit::default();
    e.look_lut.strength = 0.5;
    e.white_balance = WhiteBalance::Custom {
        temperature: 4000.0,
        tint: 0.01,
    };
    e.camera.look_table = !e.camera.look_table;
    e.light.exposure = 1.0;
    e.light.baseline = Some(-0.5);
    e.display_curve = DisplayCurve::Agx;
    e.color.saturation = 0.4;
    e.curves.rgb = vec![[0.0, 0.1], [1.0, 1.0]];
    e.mixer.hue[0] = 0.2;
    e.bw.enabled = !e.bw.enabled;
    e.negative.enabled = true;
    e.negative.base = [0.7, 0.4, 0.25];
    e.negative.base_source = greycard_edit::BaseSource::Sampled;
    e.negative.exposure = 0.5;
    e.negative.balance = [0.2, 0.0, -0.1];
    e.negative.auto_black_white = false;
    e.grading.balance = -0.3;
    e.tint.amount = 0.25;
    e.detail.texture = 0.3;
    e.noise.strength += 0.5;
    e.noise.learned_strength = 0.25;
    e.lens.enabled = !e.lens.enabled;
    e.sharpen.enabled = !e.sharpen.enabled;
    e.output_sharpen.enabled = !e.output_sharpen.enabled;
    e.vignette.amount = -0.4;
    e.vignette.place = greycard_edit::vignette::Place::Display;
    e.grain.amount = 0.3;
    e.effects.bloom.amount = 0.2;
    e.effects.halation.amount = 0.4;
    e.effects.diffusion.enabled = false;
    e.lens_blur.enabled = true;
    e.lens_blur.focus = Some(0.3);
    e.film.enabled = true;
    e.film.negative = "kodak_portra_400".into();
    e.film.base = Some(-0.3);
    e.film.set_halation(0.0);
    e.film.set_grain(1.5);
    e.film.format = greycard_edit::FilmFormat::FourFive;
    e.demosaic = Demosaic::Rcd;
    e.highlight_fill = Some("hl-1".into());
    e.geometry.crop = Some(Crop {
        x: 0.1,
        y: 0.1,
        w: 0.6,
        h: 0.6,
    });
    e.geometry.aspect = Aspect::Original;
    e.geometry.portrait = true;
    e.geometry.past_edge = true;
    e.geometry.fill_edge = true;
    e.geometry.turns = 1;
    e.geometry.flip = true;
    e.geometry.angle = 3.0;
    e.geometry.vertical = 5.0;
    e.geometry.horizontal = -2.0;
    e.geometry.desqueeze = 1.5;
    e
}

/// Table: every section with a header reset, reset alone on an edit
/// with them all moved, stands where a new edit has it and leaves
/// every other section as it was; all of them reset together are the
/// new edit, so no part of the edit a section shows is left out.
/// And a mask's: each of its sections back to a new mask's, the
/// global, the other mask, and the mask's own shapes and switches
/// left alone.
#[test]
fn every_header_reset_puts_back_what_a_new_edit_has() {
    let original = Edit::default();
    let moved = moved();
    for name in SECTIONS {
        assert!(
            !section_at_reset(&moved, &original, None, name),
            "{name} starts moved"
        );
    }
    for name in SECTIONS {
        let mut e = moved.clone();
        assert!(reset_section(&mut e, &original, None, name), "{name}");
        for other in SECTIONS {
            assert_eq!(
                section_at_reset(&e, &original, None, other),
                other == name,
                "{name} reset, then {other}"
            );
        }
    }
    let mut all = moved.clone();
    for name in SECTIONS {
        reset_section(&mut all, &original, None, name);
    }
    assert_eq!(all, original, "every section reset is a new edit");
    // The fill of its corners alone is the Crop section moved.
    let mut filled = original.clone();
    filled.geometry.fill_edge = true;
    assert!(!section_at_reset(&filled, &original, None, "crop"));
    // Not a section here: no reset, nothing moved.
    for name in ["mask", "retouch", "proof", "monitor", "metadata"] {
        let mut e = moved.clone();
        assert!(!reset_section(&mut e, &original, None, name), "{name}");
        assert_eq!(e, moved);
    }

    // A mask's.
    let mut masked = moved.clone();
    for id in [1, 2] {
        masked.adjustments.push(Adjustment {
            id,
            name: format!("Mask {id}"),
            look: moved_look(),
            opacity: 0.6,
            ..Adjustment::default()
        });
    }
    for name in MASK_SECTIONS {
        assert!(
            !section_at_reset(&masked, &original, Some(0), name),
            "{name}"
        );
        let mut e = masked.clone();
        assert!(reset_section(&mut e, &original, Some(0), name), "{name}");
        for other in MASK_SECTIONS {
            assert_eq!(
                section_at_reset(&e, &original, Some(0), other),
                other == name,
                "mask: {name} reset, then {other}"
            );
        }
        assert_eq!(e.adjustments[1], masked.adjustments[1], "{name}");
        e.adjustments.clear();
        let mut global = masked.clone();
        global.adjustments.clear();
        assert_eq!(e, global, "{name}: the global look is left alone");
    }
    let mut all = masked.clone();
    for name in MASK_SECTIONS {
        reset_section(&mut all, &original, Some(0), name);
    }
    let a = &all.adjustments[0];
    assert_eq!(a.look, Look::default());
    assert_eq!(a.look.white_balance, LocalWhite::Off);
    assert_eq!((a.id, a.opacity, a.enabled), (1, 0.6, true));
    // A Develop-only section has no reset on a mask; a mask that is
    // not there, none at all.
    let mut e = masked.clone();
    assert!(!reset_section(&mut e, &original, Some(0), "noise"));
    assert!(!reset_section(&mut e, &original, Some(5), "light"));
    assert_eq!(e, masked);
}

/// The film switched on and off again keeps the stocks it named, and
/// its reset is hidden: off, it renders as one never touched. Switched
/// back on it is lit, with the same stocks; off where a new edit has
/// it on, it is lit too.
#[test]
fn the_films_reset_is_hidden_once_it_is_off_again() {
    let (app, state) = open_with(Edit::default());
    let pack = greycard_engine::film::made_pack();
    crate::panel::film::offer(&app, pack.clone());
    assert!(!live(&app, "film"), "never touched");
    let switch = |on: bool| {
        app.set_film_enabled(on);
        app.invoke_develop_changed();
        save(&app, &state);
    };
    switch(true);
    let on = current(&state).film;
    assert!(on.enabled && !on.negative.is_empty() && !on.paper.is_empty());
    assert!(live(&app, "film"), "on");
    switch(false);
    let off = current(&state).film;
    assert!(!off.enabled);
    assert_eq!((&off.negative, &off.paper), (&on.negative, &on.paper));
    assert!(!live(&app, "film"), "off again");
    switch(true);
    let again = current(&state).film;
    assert_eq!((again.negative, again.paper), (on.negative, on.paper));
    assert!(live(&app, "film"), "on once more");

    let mut start = Edit::default();
    start.film.enabled = true;
    assert!(!section_at_reset(&Edit::default(), &start, None, "film"));
}

/// Each header in `app.slint` that draws a reset is wired to its own
/// section: the instance under `if section == "x"` reads
/// `section-resets.x` and sends its own name. Develop's sections and
/// the Crop tab's are [`SECTIONS`], each once; the Masks tab's are
/// [`MASK_SECTIONS`], each once more where it is an instance of its
/// own (its white balance and its Detail) or shared with Develop.
#[test]
fn the_window_draws_a_reset_on_every_section_that_has_one() {
    let text = std::fs::read_to_string(
        std::path::Path::new(greycard_slint::PANEL_DIR)
            .parent()
            .unwrap()
            .join("app.slint"),
    )
    .unwrap();
    // (section, tab condition, wired field, sends its own name)
    let mut headers: Vec<(String, String, String, bool)> = Vec::new();
    let mut block: Option<(String, String)> = None;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("if section == \"") {
            let name = rest.split('"').next().unwrap().to_string();
            block = Some((name, line.to_string()));
        } else if let Some(f) = line.strip_prefix("reset-live: root.section-resets.") {
            let (name, cond) = block.clone().expect("a reset inside a section's block");
            headers.push((name, cond, f.trim_end_matches(';').to_string(), false));
        } else if line == "reset-clicked => { root.section-reset(section); }" {
            headers.last_mut().expect("its reset-live first").3 = true;
        }
    }
    for (name, cond, wired, sends) in &headers {
        assert_eq!(name, wired, "{cond}");
        assert!(sends, "{cond}: sends its own name");
    }
    let names = |pick: &dyn Fn(&str) -> bool| -> Vec<String> {
        let mut v: Vec<String> = headers
            .iter()
            .filter(|(_, cond, ..)| pick(cond))
            .map(|(n, ..)| n.clone())
            .collect();
        v.sort_unstable();
        v
    };
    let sorted = |s: &[&str]| {
        let mut v: Vec<String> = s.iter().map(|n| n.to_string()).collect();
        v.sort_unstable();
        v
    };
    let develop = names(&|c| c.contains("\"Develop\"") || !c.contains("shown-tab"));
    assert_eq!(develop, sorted(SECTIONS), "Develop's and the Crop tab's");
    let masks = names(&|c| c.contains("\"Masks\""));
    assert_eq!(masks, sorted(MASK_SECTIONS), "a mask's");
}

/// The panel's edit made a state, as the save timer makes it.
fn save(app: &App, state: &Rc<Shared>) {
    let mut st = state.borrow_mut();
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    crate::panel::edit::save_edit(&mut st, edit);
    crate::panel::history::show_history(&st, app);
}

fn current(state: &Rc<Shared>) -> Edit {
    let st = state.borrow();
    st.line(st.current.unwrap()).unwrap().current().clone()
}

fn steps(state: &Rc<Shared>) -> usize {
    let st = state.borrow();
    st.line(st.current.unwrap()).unwrap().history.len()
}

fn panel(app: &App, state: &Rc<Shared>) -> Edit {
    let st = state.borrow();
    read_edit(app, &st.develop.edit, st.develop.target)
}

fn live(app: &App, name: &str) -> bool {
    *field(&mut app.get_section_resets(), name).expect("a section with a reset")
}

/// A window over two frames, the first holding `edit` and open, its
/// develop landed at 6000 by 4000, so a crop is fitted as it is on a
/// real frame.
fn open_with(edit: Edit) -> (App, Rc<Shared>) {
    open_files(edit, folder(2))
}

/// [`open_with`] over `files`.
fn open_files(edit: Edit, files: Vec<std::path::PathBuf>) -> (App, Rc<Shared>) {
    let app = window(files.len());
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, files);
    state.borrow_mut().sidecars[0].record(edit);
    app.invoke_select(0);
    state.borrow_mut().develop.source_size = (6000, 4000);
    (app, state)
}

/// A click at the middle of the reset in the header of the section
/// of the type `section`.
fn click_reset(app: &App, section: &str) {
    let (at, size) = header_reset(app, section);
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// A click on `title`'s reset through the window puts back the
/// section alone (`expect` is the edit it should leave), as one
/// step, every fold and the order as they were, the icon hidden
/// after; one undo brings the edit before back, the icon shown again.
fn resets_through_the_window(
    app: &App,
    state: &Rc<Shared>,
    title: &str,
    name: &str,
    expect: &Edit,
) {
    let before = current(state);
    assert!(live(app, name), "{title}: lit before");
    let folds = || -> Vec<bool> {
        crate::panel::edit::FOLDS
            .iter()
            .map(|(_, get, _)| get(app))
            .collect()
    };
    let (folded, order) = (folds(), app.get_develop_order());
    let n = steps(state);
    let other = state.borrow().sidecars[1].clone();

    click_reset(app, title);
    assert_eq!(&current(state), expect, "{title}");
    assert_eq!(steps(state), n + 1, "{title}: one step");
    assert_eq!(&panel(app, state), expect, "{title}: the panel shows it");
    assert_eq!(folds(), folded, "{title}: nothing folded or opened");
    assert!(
        slint::Model::iter(&app.get_develop_order()).eq(slint::Model::iter(&order)),
        "{title}: nothing moved"
    );
    assert!(
        !live(app, name),
        "{title}: dimmed after: {:?}, {:?}",
        app.get_section_resets(),
        panel(app, state).geometry
    );
    assert_eq!(state.borrow().sidecars[1], other, "the other frame");

    app.invoke_undo();
    assert_eq!(current(state), before, "{title}: undone");
    assert_eq!(panel(app, state), before);
    assert!(live(app, name), "{title}: lit again");
}

/// LOOK's switch takes the look off the picture and keeps the table and
/// its strength, its rows deaf meanwhile; its header's reset puts
/// back no look at full strength, switched on.
#[test]
fn the_look_switches_off_and_resets_through_its_header() {
    use greycard_edit::look::{LookLut, LutChoice, NONE};
    let mut edit = Edit {
        look_lut: LookLut {
            enabled: true,
            lut: LutChoice::Named("Slide".into()),
            strength: 0.6,
        },
        ..Edit::default()
    };
    edit.light.exposure = 0.5;
    let (app, state) = open_with(edit.clone());
    assert!(app.get_look_enabled());
    app.set_look_enabled(false);
    app.invoke_view_changed();
    save(&app, &state);
    let mut off = edit;
    off.look_lut.enabled = false;
    assert_eq!(current(&state), off, "the look and its strength kept");
    assert_eq!(panel(&app, &state), off);

    let row = crate::testing::keyed(&app, "LookSection::look-row", NONE).expect("None's row");
    row.invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert_eq!(
        app.get_look_name(),
        "Slide",
        "a row picks nothing while off"
    );

    let mut expect = off;
    expect.look_lut = LookLut::default();
    resets_through_the_window(&app, &state, "LookSection", "look", &expect);
    assert!(!app.get_look_enabled(), "the undo brought the switch back");
}

/// LOOK's list put up again before the panel has rested leaves a switch
/// and a strength just moved as they were set: the section unfolded
/// right after its header's switch, or the picture's curve changed.
#[test]
fn a_look_switched_off_stays_off_as_its_list_is_put_up_again() {
    use greycard_edit::look::{LookLut, LutChoice};
    let edit = Edit {
        look_lut: LookLut {
            enabled: true,
            lut: LutChoice::Named("Slide".into()),
            strength: 0.6,
        },
        ..Edit::default()
    };
    let (app, state) = open_with(edit.clone());
    let mut off = edit;
    off.look_lut.enabled = false;
    off.look_lut.strength = 0.25;
    for what in ["unfolded", "the curve"] {
        app.set_look_enabled(false);
        app.set_look_strength(0.25);
        app.invoke_view_changed();
        assert!(
            state.borrow().develop.edit.look_lut.enabled,
            "{what}: the panel has not rested"
        );
        if what == "unfolded" {
            app.invoke_looks_wanted();
        } else {
            app.invoke_look_curve_changed();
        }
        assert_eq!(panel(&app, &state), off, "{what}");
    }
    save(&app, &state);
    assert_eq!(current(&state), off, "and is what is saved");
}

#[test]
fn light_resets_through_its_header() {
    let mut edit = Edit::default();
    edit.light.exposure = 1.25;
    edit.light.tone.contrast = 1.3;
    edit.light.enabled = false;
    edit.color.saturation = 0.4;
    edit.vignette.amount = -0.3;
    let (app, state) = open_with(edit.clone());
    let mut expect = edit.clone();
    expect.light = Default::default();
    resets_through_the_window(&app, &state, "LightSection", "light", &expect);
}

#[test]
fn negative_resets_through_its_header() {
    let mut edit = Edit::default();
    edit.negative.enabled = true;
    edit.negative.base = [0.7, 0.4, 0.25];
    edit.negative.base_source = greycard_edit::BaseSource::Sampled;
    edit.negative.exposure = 0.5;
    edit.negative.balance = [0.2, 0.0, -0.1];
    edit.negative.black = [0.05; 3];
    edit.negative.white = [1.9; 3];
    edit.negative.auto_black_white = false;
    let (app, state) = open_with(edit.clone());
    // NEGATIVE is the Film tab's.
    app.set_panel_tab("Film".into());
    let mut expect = edit.clone();
    expect.negative = Default::default();
    resets_through_the_window(&app, &state, "NegativeSection", "negative", &expect);
}

#[test]
fn white_balance_resets_to_as_shot_through_its_header() {
    // A tint the panel's f32 slider holds exactly.
    let mut edit = Edit {
        white_balance: WhiteBalance::Custom {
            temperature: 4300.0,
            tint: 0.0078125,
        },
        ..Edit::default()
    };
    edit.light.exposure = 0.5;
    let (app, state) = open_with(edit.clone());
    assert!(!app.get_as_shot());
    let mut expect = edit.clone();
    expect.white_balance = WhiteBalance::AsShot;
    resets_through_the_window(
        &app,
        &state,
        "WhiteBalanceSection",
        "white-balance",
        &expect,
    );
    click_reset(&app, "WhiteBalanceSection");
    assert!(app.get_as_shot());
}

#[test]
fn the_tone_curve_resets_through_its_header() {
    let mut edit = Edit::default();
    edit.curves.rgb = vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]];
    edit.curves.red = vec![[0.0, 0.05], [1.0, 1.0]];
    edit.curves.parametric.darks = 0.3;
    edit.curves.enabled = false;
    edit.mixer.hue[1] = 0.2;
    let (app, state) = open_with(edit.clone());
    let mut expect = edit.clone();
    expect.curves = Default::default();
    resets_through_the_window(&app, &state, "CurvesSection", "curves", &expect);
}

/// Color grading had a Reset button already; the header's does the
/// whole section, its switch too, and the button stays.
#[test]
fn color_grading_resets_through_its_header_beside_its_button() {
    let mut edit = Edit::default();
    edit.grading.enabled = false;
    edit.grading.balance = 0.5;
    edit.grading.shadows.hue = 200.0;
    edit.grading.shadows.saturation = 0.4;
    edit.grading.harmonize(
        Some(greycard_edit::harmony::Rule::Triad),
        greycard_edit::grading::Range::Shadows,
    );
    edit.tint.amount = 0.2;
    let (app, state) = open_with(edit.clone());
    let mut expect = edit.clone();
    expect.grading = Default::default();
    resets_through_the_window(&app, &state, "GradingSection", "grading", &expect);
    // The panel builds only what is in its view, and what sits
    // above a section depends on the machine, so the button is
    // looked for by its id down the whole panel, never by where
    // it falls. (Its label is its text's, so it is no button named
    // "Reset" to a screen reader's search.)
    use i_slint_backend_testing::ElementHandle;
    let (_, end) = crate::testing::panel_scroll_and_end(&app);
    let own = (0..=(end / 200.0).ceil() as usize).find_map(|step| {
        app.set_panel_scroll(-(step as f32 * 200.0).min(end));
        crate::testing::settle(&app);
        ElementHandle::find_by_element_id(&app, "GradingSection::own-reset").next()
    });
    let own = own.expect("the section's own Reset is still in its body");
    assert!(own.size().width > 0.0 && own.size().height > 0.0);
}

/// The Crop tab's CROP: the crop, its aspect and its Portrait back,
/// the straighten and the keystone left; then PERSPECTIVE alone.
#[test]
fn the_crop_resets_through_its_header() {
    let mut edit = Edit::default();
    edit.geometry.crop = Some(Crop {
        x: 0.2,
        y: 0.1,
        w: 0.4,
        h: 0.6,
    });
    edit.geometry.aspect = Aspect::Ratio { w: 1.0, h: 1.0 };
    edit.geometry.angle = 2.0;
    edit.geometry.vertical = 4.0;
    edit.geometry.desqueeze = 1.33;
    let (app, state) = open_with(edit.clone());
    app.set_panel_tab("Crop".into());
    app.invoke_tab_changed("Crop".into());
    let mut expect = edit.clone();
    expect.geometry.crop = None;
    expect.geometry.aspect = Aspect::Free;
    resets_through_the_window(&app, &state, "CropSection", "crop", &expect);
    let mut expect = edit.clone();
    expect.geometry.vertical = 0.0;
    expect.geometry.desqueeze = 1.0;
    resets_through_the_window(&app, &state, "PerspectiveSection", "perspective", &expect);
}

/// On the Masks tab the chosen mask's white balance goes to none of
/// its own: off, no light kept, Follow global off. The other mask,
/// the mask's other sections, and the global are left; then its
/// Light alone.
#[test]
fn a_masks_white_balance_resets_to_none_of_its_own() {
    let mut edit = Edit {
        white_balance: WhiteBalance::Custom {
            temperature: 5000.0,
            tint: 0.0,
        },
        ..Edit::default()
    };
    for id in [1, 2] {
        edit.adjustments.push(Adjustment {
            id,
            name: format!("Lamp {id}"),
            look: moved_look(),
            ..Adjustment::default()
        });
    }
    edit.adjustments[0].look.white_balance = LocalWhite::Relative {
        mired: 20.0,
        tint: 0.0,
    };
    let (app, state) = open_with(edit.clone());
    app.set_panel_tab("Masks".into());
    app.invoke_tab_changed("Masks".into());
    app.invoke_target_changed(1);
    assert!(app.get_local_wb_on() && app.get_local_wb_relative());
    let mut expect = edit.clone();
    expect.adjustments[0].look.white_balance = LocalWhite::Off;
    resets_through_the_window(
        &app,
        &state,
        "WhiteBalanceSection",
        "white-balance",
        &expect,
    );
    click_reset(&app, "WhiteBalanceSection");
    assert!(!app.get_local_wb_on() && !app.get_local_wb_kept() && !app.get_local_wb_relative());
    let mut expect = current(&state);
    expect.adjustments[0].look.light = Default::default();
    click_reset(&app, "LightSection");
    assert_eq!(current(&state), expect);
    assert_eq!(current(&state).adjustments[1].look, moved_look());
    assert_eq!(current(&state).white_balance, edit.white_balance);
}

/// A press on the reset that turns into a drag moves no section and
/// resets nothing; at a section's defaults there is none, and a
/// reset arriving anyway does nothing; a slider moved and not yet
/// saved brings it at once, and its reset records the move first.
#[test]
fn the_reset_neither_drags_nor_folds_its_section() {
    let mut edit = Edit::default();
    edit.light.exposure = 0.75;
    let (app, state) = open_with(edit.clone());
    let order = app.get_develop_order();
    let folded = app.get_collapsed_light();
    let n = steps(&state);
    let (at, size) = header_reset(&app, "LightSection");
    let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
    let path: Vec<(f32, f32)> = (0..=12).map(|i| (x, y + 6.0 * i as f32)).collect();
    crate::testing::drag(&app, &path);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    slint::platform::update_timers_and_animations();
    assert!(slint::Model::iter(&app.get_develop_order()).eq(slint::Model::iter(&order)));
    assert_eq!(app.get_collapsed_light(), folded);
    assert_eq!(current(&state), edit);
    assert_eq!(steps(&state), n);

    // At its defaults the color section's is not there to click.
    assert!(!live(&app, "color"));
    crate::testing::header(&app, "ColorSection");
    assert!(
        crate::testing::section_part(&app, "ColorSection", "Section::reset-button").is_none(),
        "hidden at its defaults"
    );
    // One arriving all the same is nothing.
    app.invoke_section_reset("color".into());
    assert_eq!(steps(&state), n);
    assert_eq!(current(&state), edit);
    let folded = app.get_collapsed_color();

    app.set_saturation(0.5);
    app.invoke_view_changed();
    assert!(live(&app, "color"));
    click_reset(&app, "ColorSection");
    assert_eq!(steps(&state), n + 2);
    assert_eq!(current(&state), edit);
    assert_eq!(app.get_collapsed_color(), folded);
    app.invoke_undo();
    assert_eq!(current(&state).color.saturation, 0.5);
    save(&app, &state);
}

/// Color's reset turns its switch back on.
#[test]
fn color_resets_its_switch_too() {
    let mut edit = Edit::default();
    edit.color.enabled = false;
    edit.color.vibrance = 0.2;
    let (app, state) = open_with(edit.clone());
    let mut expect = edit.clone();
    expect.color = Default::default();
    assert!(expect.color.enabled);
    resets_through_the_window(&app, &state, "ColorSection", "color", &expect);
}

/// A section whose switch is dead does not reset, though a click
/// reach it: the global mixer under black and white, and a
/// monochrome frame's white balance.
#[test]
fn a_superseded_section_refuses_its_reset() {
    let mut edit = Edit::default();
    edit.bw.enabled = true;
    edit.mixer.hue[0] = 0.3;
    edit.white_balance = WhiteBalance::Custom {
        temperature: 4000.0,
        tint: 0.0,
    };
    let (app, state) = open_with(edit.clone());
    assert!(!live(&app, "mixer"));
    let n = steps(&state);
    app.invoke_section_reset("mixer".into());
    assert_eq!((current(&state), steps(&state)), (edit.clone(), n));

    assert!(live(&app, "white-balance"));
    {
        let mut st = state.borrow_mut();
        let path = st.path_of(0).clone();
        st.develop.monochromes.insert(path);
    }
    app.invoke_section_reset("white-balance".into());
    assert_eq!((current(&state), steps(&state)), (edit, n));
}

/// On a picture the Light section shows no display curve, and its
/// reset leaves the curve as it is; on a raw it puts it back.
#[test]
fn light_leaves_a_pictures_display_curve() {
    let mut edit = Edit::for_picture();
    edit.display_curve = DisplayCurve::Agx;
    edit.light.exposure = 0.5;
    let files = vec![
        std::path::PathBuf::from("/nowhere/a.jpg"),
        std::path::PathBuf::from("/nowhere/b.jpg"),
    ];
    let (app, state) = open_files(edit.clone(), files);
    let mut expect = edit.clone();
    expect.light = Default::default();
    resets_through_the_window(&app, &state, "LightSection", "light", &expect);

    let edit = Edit {
        display_curve: DisplayCurve::Agx,
        ..Edit::default()
    };
    let (app, state) = open_with(edit.clone());
    assert!(live(&app, "light"), "the curve alone is the section moved");
    resets_through_the_window(&app, &state, "LightSection", "light", &Edit::default());
}

/// Rotate's reset on a crop that is not the whole plane, at a real
/// frame's size: a straighten taken back refits the crop to the
/// plane, as the slider would, and keeps it inside.
#[test]
fn rotate_refits_a_crop_its_straighten_took_back() {
    let edit = Edit {
        geometry: greycard_edit::geometry::Geometry {
            angle: 4.0,
            crop: Some(Crop {
                x: 0.2,
                y: 0.2,
                w: 0.6,
                h: 0.6,
            }),
            ..Default::default()
        },
        ..Edit::default()
    };
    let (app, state) = open_with(edit);
    crop_tab(&app);
    click_reset(&app, "RotateSection");
    let after = current(&state).geometry;
    assert_eq!(after.angle, 0.0);
    let crop = after.crop.expect("kept");
    assert!(after.fits(&crop, 6000.0, 4000.0));
    assert!(!live(&app, "rotate") && live(&app, "crop"));
}

fn crop_tab(app: &App) {
    app.set_panel_tab("Crop".into());
    app.invoke_tab_changed("Crop".into());
}

/// Two crops the same to f32's rounding: a turn taken back is
/// `1 - (1 - x - w) - w`, which is `x` only to the last bit.
fn near(a: Option<Crop>, b: Option<Crop>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)]
            .iter()
            .all(|(p, q)| (p - q).abs() < 1e-6),
        (a, b) => a == b,
    }
}

// The review's tests, round one.

#[test]
fn review_rotate_reset_after_a_quarter_turn_keeps_the_crops_pixels() {
    let g = greycard_edit::geometry::Geometry {
        crop: Some(Crop {
            x: 0.05,
            y: 0.1,
            w: 0.5,
            h: 0.4,
        }),
        vertical: 6.0,
        ..Default::default()
    };
    let turned = g.turned(1);
    let edit = Edit {
        geometry: turned.clone(),
        ..Edit::default()
    };
    let (app, state) = open_with(edit.clone());
    crop_tab(&app);
    click_reset(&app, "RotateSection");
    let after = current(&state).geometry;
    assert_eq!(after.turns, 0);
    assert!(
        near(after.crop, g.crop),
        "the crop frames what it framed before the turn: {:?}",
        after.crop
    );
    assert_eq!(
        (after.vertical, after.horizontal),
        (g.vertical, g.horizontal),
        "the keystone on its axis"
    );
}

#[test]
fn review_rotate_reset_after_a_flip_keeps_the_crops_pixels() {
    let g = greycard_edit::geometry::Geometry {
        crop: Some(Crop {
            x: 0.05,
            y: 0.1,
            w: 0.4,
            h: 0.4,
        }),
        ..Default::default()
    };
    let flipped = g.flipped(false);
    let edit = Edit {
        geometry: flipped.clone(),
        ..Edit::default()
    };
    let (app, state) = open_with(edit.clone());
    crop_tab(&app);
    click_reset(&app, "RotateSection");
    let after = current(&state).geometry;
    assert!(!after.flip);
    assert!(
        near(after.crop, g.crop),
        "the crop frames what it framed before the flip: {:?}",
        after.crop
    );
}

/// A turn and a flip in either order, then the reset: the crop and
/// the keystone as they were before either.
#[test]
fn rotate_takes_back_a_turn_and_a_flip_in_either_order() {
    let g = greycard_edit::geometry::Geometry {
        crop: Some(Crop {
            x: 0.05,
            y: 0.1,
            w: 0.5,
            h: 0.4,
        }),
        vertical: 3.0,
        horizontal: -2.0,
        ..Default::default()
    };
    let original = Edit::default();
    for moved in [
        g.turned(1).flipped(false),
        g.flipped(false).turned(1),
        g.turned(3).flipped(true),
        g.flipped(true).turned(2),
    ] {
        let mut e = Edit {
            geometry: moved,
            ..Edit::default()
        };
        assert!(reset_section(&mut e, &original, None, "rotate"));
        let r = e.geometry;
        assert_eq!((r.turns, r.flip, r.angle), (0, false, 0.0));
        let close = |a: f32, b: f32| (a - b).abs() < 1e-6;
        let (c, o) = (r.crop.unwrap(), g.crop.unwrap());
        assert!(
            close(c.x, o.x) && close(c.y, o.y) && close(c.w, o.w) && close(c.h, o.h),
            "{c:?}"
        );
        assert_eq!((r.vertical, r.horizontal), (g.vertical, g.horizontal));
    }
}

#[test]
fn review_dimming_follows_a_frame_switch_and_undo_redo() {
    let mut e1 = Edit::default();
    e1.light.exposure = 1.0;
    let (app, state) = open_with(Edit::default());
    state.borrow_mut().sidecars[1].record(e1.clone());
    assert!(!live(&app, "light"), "frame 0 at defaults");
    app.invoke_select(1);
    crate::testing::settle(&app);
    assert_eq!(state.borrow().current, Some(1));
    assert!(
        live(&app, "light"),
        "frame 1 moved: {:?}",
        app.get_section_resets()
    );
    app.invoke_select(0);
    crate::testing::settle(&app);
    assert!(!live(&app, "light"), "back on frame 0");
    app.invoke_select(1);
    crate::testing::settle(&app);
    click_reset(&app, "LightSection");
    assert!(!live(&app, "light"));
    app.invoke_undo();
    assert!(live(&app, "light"));
    app.invoke_redo();
    assert!(!live(&app, "light"), "after redo");
}

#[test]
fn review_dimming_follows_a_mask_switch() {
    let mut edit = Edit::default();
    for id in [1, 2] {
        edit.adjustments.push(Adjustment {
            id,
            name: format!("M{id}"),
            ..Adjustment::default()
        });
    }
    edit.adjustments[0].look.light.exposure = 0.7;
    edit.color.saturation = 0.3;
    let (app, _state) = open_with(edit);
    app.set_panel_tab("Masks".into());
    app.invoke_tab_changed("Masks".into());
    app.invoke_target_changed(1);
    assert!(live(&app, "light"));
    assert!(!live(&app, "color"), "the mask's color is a new mask's");
    app.invoke_target_changed(2);
    assert!(
        !live(&app, "light"),
        "mask 2: {:?}",
        app.get_section_resets()
    );
    app.invoke_target_changed(1);
    assert!(live(&app, "light"));
    app.set_panel_tab("Develop".into());
    app.invoke_tab_changed("Develop".into());
    assert!(!live(&app, "light"));
    assert!(live(&app, "color"), "the global's color");
}

#[test]
fn review_a_reset_records_no_spurious_step_for_a_wb_the_slider_rounds() {
    let mut edit = Edit {
        white_balance: WhiteBalance::Custom {
            temperature: 4321.123,
            tint: 0.0123,
        },
        ..Edit::default()
    };
    edit.light.exposure = 0.5;
    let (app, state) = open_with(edit.clone());
    let n = steps(&state);
    click_reset(&app, "LightSection");
    assert_eq!(steps(&state), n + 1, "one step");
    assert_eq!(
        current(&state).white_balance,
        edit.white_balance,
        "WB untouched"
    );
    // Nor written later, by a save still to come.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
    slint::platform::update_timers_and_animations();
    assert_eq!(steps(&state), n + 1);
    assert_eq!(current(&state).white_balance, edit.white_balance);
}

/// The reset's empty room is the header's whether a reset was ever
/// shown there or one just went: a click there folds the section,
/// on a frame whose Light was never moved and right after Light's
/// reset alike, and folds it back.
#[test]
fn the_empty_room_folds_as_the_header_either_way() {
    let mut edit = Edit::default();
    edit.light.exposure = 0.5;
    let (app, state) = open_with(edit);
    app.set_collapsed_light(false);
    // The switch, found whether or not the reset is there, and the
    // reset's room a fixed way left of it.
    let switch = |app: &App| {
        let (at, size) =
            crate::testing::section_bounds(app, "LightSection", "Section::header-switch");
        (at.x, at.y + size.height / 2.0)
    };
    let (at, size) = header_reset(&app, "LightSection");
    let left = switch(&app).0 - (at.x + size.width / 2.0);
    let room = |app: &App| {
        let (x, y) = switch(app);
        (x - left, y)
    };
    let later = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
        slint::platform::update_timers_and_animations();
    };
    // Found afresh before each click: a reset or a fold can change
    // the panel's height, and with the panel scrolled its scroll is
    // then held to the new end, which carries the header from under
    // a pointer that stays where it was. That, not the reset's
    // touch area, is what a click at the old place missed.
    let (x, y) = room(&app);
    click(&app, x, y);
    assert_eq!(current(&state).light, Default::default());
    assert!(!live(&app, "light"));
    assert!(!app.get_collapsed_light(), "the reset folds nothing");
    later();
    let (x, y) = room(&app);
    click(&app, x, y);
    later();
    assert!(
        app.get_collapsed_light(),
        "the empty room folds, just after"
    );
    let (x, y) = room(&app);
    click(&app, x, y);
    later();
    assert!(!app.get_collapsed_light(), "and opens");
    assert_eq!(current(&state).light, Default::default());

    // A window where Light's reset was never shown: the same room,
    // the same fold.
    let (app, state) = open_with(Edit::default());
    app.set_collapsed_light(false);
    assert!(!live(&app, "light"));
    let (x, y) = room(&app);
    click(&app, x, y);
    later();
    assert!(app.get_collapsed_light(), "the empty room folds, never lit");
    assert_eq!(steps(&state), 0);
}

/// A scratch folder for a test that writes sidecars.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("greycard-{name}-{}", std::process::id()));
    crate::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).expect("a temp dir");
    dir
}

// The review's tests, round two.

/// Every combination: turns 0-3 and flip of the Original, a crop or
/// none, every aspect, Portrait both ways, a keystone on both axes
/// or none, a straighten, and every sequence of up to three moves;
/// Crop's and Perspective's resets leave the turn, and each other's
/// part, alone.
#[test]
fn review_rotate_property() {
    use greycard_edit::geometry::Geometry;
    #[derive(Clone, Copy, Debug)]
    enum M {
        T(i32),
        F(bool),
    }
    let moves = [M::T(1), M::T(2), M::T(3), M::F(false), M::F(true)];
    let mut seqs: Vec<Vec<M>> = vec![vec![]];
    for _ in 0..3 {
        let mut next = seqs.clone();
        for s in &seqs {
            if s.len() < 3 {
                for m in moves {
                    let mut t = s.clone();
                    t.push(m);
                    next.push(t);
                }
            }
        }
        seqs = next;
    }
    seqs.sort_by_key(|s| format!("{s:?}"));
    seqs.dedup_by_key(|s| format!("{s:?}"));
    let crops = [
        Some(Crop {
            x: 0.05,
            y: 0.1,
            w: 0.5,
            h: 0.4,
        }),
        None,
    ];
    let aspects = [
        Aspect::Free,
        Aspect::Original,
        Aspect::Ratio { w: 3.0, h: 2.0 },
    ];
    let (mut n, mut bad) = (0, Vec::new());
    for crop in crops {
        for aspect in aspects {
            for portrait in [false, true] {
                for (v, h, stretch, shear, strength) in [
                    (0.0f32, 0.0f32, 0.0f32, 0.0f32, 100.0f32),
                    (4.0, -3.0, 0.0, 0.0, 60.0),
                    (4.0, -3.0, 12.0, -2.0, 100.0),
                ] {
                    for angle in [0.0f32, 3.5] {
                        for ot in 0..4u8 {
                            for of in [false, true] {
                                let mut o = Edit::default();
                                o.geometry.turns = ot;
                                o.geometry.flip = of;
                                let base = Geometry {
                                    turns: ot,
                                    flip: of,
                                    angle: 0.0,
                                    vertical: v,
                                    horizontal: h,
                                    stretch,
                                    shear,
                                    strength,
                                    desqueeze: 1.0,
                                    crop,
                                    aspect,
                                    portrait,
                                    past_edge: false,
                                    fill_edge: false,
                                    decided: false,
                                };
                                for s in &seqs {
                                    let mut g = base.clone();
                                    g.angle = angle;
                                    for m in s {
                                        g = match *m {
                                            M::T(k) => g.turned(k),
                                            M::F(vv) => g.flipped(vv),
                                        };
                                    }
                                    let moved = Edit {
                                        geometry: g.clone(),
                                        ..Edit::default()
                                    };
                                    let mut e = moved.clone();
                                    reset_section(&mut e, &o, None, "rotate");
                                    let r = &e.geometry;
                                    n += 1;
                                    let ok = r.turns == base.turns
                                        && r.flip == base.flip
                                        && r.angle == base.angle
                                        && (r.vertical - base.vertical).abs() < 1e-6
                                        && (r.horizontal - base.horizontal).abs() < 1e-6
                                        && r.stretch == base.stretch
                                        && r.shear == base.shear
                                        && r.strength == base.strength
                                        && near(r.crop, base.crop)
                                        && r.aspect == base.aspect
                                        && r.portrait == base.portrait;
                                    if !ok {
                                        bad.push(format!("{s:?} from {base:?} gave {r:?}"));
                                    }
                                    for other in ["crop", "perspective"] {
                                        let mut e2 = moved.clone();
                                        reset_section(&mut e2, &o, None, other);
                                        let r2 = &e2.geometry;
                                        if (r2.turns, r2.flip, r2.angle)
                                            != (g.turns, g.flip, g.angle)
                                        {
                                            bad.push(format!("{other} moved the turn"));
                                        }
                                        if other == "perspective" && r2.crop != g.crop {
                                            bad.push("perspective moved the crop".into());
                                        }
                                        if other == "crop"
                                            && (
                                                r2.vertical,
                                                r2.horizontal,
                                                r2.stretch,
                                                r2.shear,
                                                r2.strength,
                                            ) != (
                                                g.vertical,
                                                g.horizontal,
                                                g.stretch,
                                                g.shear,
                                                g.strength,
                                            )
                                        {
                                            bad.push("crop moved the perspective".into());
                                        }
                                        if other == "perspective"
                                            && (r2.stretch, r2.shear) != (0.0, 0.0)
                                        {
                                            bad.push("perspective left a stretch".into());
                                        }
                                        if other == "perspective" && r2.strength != 100.0 {
                                            bad.push("perspective left a strength".into());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {n} bad, first: {:?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
}

/// The fast second click of a double-click on the reset folds
/// nothing.
#[test]
fn review_double_click_on_reset_does_not_fold() {
    let mut edit = Edit::default();
    edit.light.exposure = 0.75;
    let (app, state) = open_with(edit);
    let folded = app.get_collapsed_light();
    let (at, size) = header_reset(&app, "LightSection");
    let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
    click(&app, x, y);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(60));
    slint::platform::update_timers_and_animations();
    click(&app, x, y);
    slint::platform::update_timers_and_animations();
    assert_eq!(current(&state).light, Default::default(), "reset");
    assert_eq!(
        app.get_collapsed_light(),
        folded,
        "the second click folded LIGHT"
    );
}

/// A slider of another section moved and not yet saved, then a
/// reset: two steps, the move kept, the save's timer stopped, the
/// disk the history's top, and nothing recorded later.
#[test]
fn review_pending_then_reset_on_disk() {
    let dir = scratch("pending-reset");
    let files = vec![dir.join("IMG_0001.CR3"), dir.join("IMG_0002.CR3")];
    for f in &files {
        std::fs::write(f, b"not a raw").unwrap();
    }
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let mut edit = Edit {
        white_balance: WhiteBalance::Custom {
            temperature: 4_321.123_456_789,
            tint: 0.012_345_678_9,
        },
        ..Edit::default()
    };
    edit.light.exposure = 0.7;
    edit.grading.balance = 0.123_456_7;
    state.borrow_mut().sidecars[0].record(edit.clone());
    app.invoke_select(0);
    state.borrow_mut().develop.source_size = (6000, 4000);
    let n = steps(&state);
    app.set_saturation(0.5);
    app.invoke_view_changed();
    assert!(state.borrow().develop.save_timer.running());
    click_reset(&app, "LightSection");
    assert!(
        !state.borrow().develop.save_timer.running(),
        "the save's timer stopped"
    );
    assert_eq!(steps(&state), n + 2);
    let got = current(&state);
    assert_eq!(got.color.saturation, 0.5);
    assert_eq!(got.light, greycard_edit::Light::default());
    let saved = greycard_edit::Sidecar::load_as_file(&files[0])
        .unwrap()
        .expect("written");
    assert_eq!(*saved.current(), got, "the disk is the history's top");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
    slint::platform::update_timers_and_animations();
    assert_eq!(steps(&state), n + 2, "nothing recorded later");
    app.invoke_undo();
    assert_eq!(current(&state).color.saturation, 0.5);
    assert_eq!(current(&state).light, edit.light);
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// No move waiting: one step, every other field bit for bit, the
/// disk the history's top.
#[test]
fn review_no_pending_one_step_bit_for_bit_on_disk() {
    let dir = scratch("no-pending-reset");
    let files = vec![dir.join("IMG_0001.CR3"), dir.join("IMG_0002.CR3")];
    for f in &files {
        std::fs::write(f, b"not a raw").unwrap();
    }
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let mut edit = moved();
    edit.white_balance = WhiteBalance::Custom {
        temperature: 4_321.123_456_789,
        tint: 0.012_345_678_9,
    };
    edit.geometry = Default::default();
    // `moved` turns the look table's switch on over the file's own
    // profile, which a sidecar never writes (no table to switch);
    // here the edit has to be one a sidecar holds.
    edit.camera = Default::default();
    state.borrow_mut().sidecars[0].record(edit.clone());
    app.invoke_select(0);
    state.borrow_mut().develop.source_size = (6000, 4000);
    let n = steps(&state);
    click_reset(&app, "ColorSection");
    assert_eq!(steps(&state), n + 1);
    let mut expect = edit.clone();
    expect.color = Default::default();
    assert_eq!(current(&state), expect);
    let saved = greycard_edit::Sidecar::load_as_file(&files[0])
        .unwrap()
        .expect("written");
    assert_eq!(*saved.current(), expect);
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// The headers' resets drawn, for a look by eye: the Develop panel,
/// a mask's sections, and the Crop tab, in Charcoal and Light, the
/// icon at rest (lit where its section moved, dimmed where not) and
/// under the pointer with its tip. Written to the folder
/// `GREYCARD_RESET_CAPTURES` names, and only then.
#[test]
fn capture_the_header_resets() {
    let Some(dir) = std::env::var_os("GREYCARD_RESET_CAPTURES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::testing::drawing_backend();
    let mut edit = Edit::default();
    edit.light.exposure = 0.6;
    edit.curves.parametric.darks = 0.2;
    edit.geometry.crop = Some(Crop {
        x: 0.1,
        y: 0.1,
        w: 0.7,
        h: 0.7,
    });
    edit.adjustments.push(Adjustment {
        id: 1,
        name: "Une lampe au long nom".into(),
        look: moved_look(),
        ..Adjustment::default()
    });
    let (app, _state) = open_with(edit);
    app.set_collapsed_light(true);
    app.set_collapsed_wb(true);
    app.set_collapsed_color(true);
    app.set_collapsed_curves(true);
    app.set_collapsed_look(true);
    app.set_collapsed_camera(true);
    let shot = |name: &str| {
        // Not `testing::settle`, whose pointer move would end a hover.
        for _ in 0..5 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
            slint::platform::update_timers_and_animations();
        }
        let s = app.window().take_snapshot().expect("a drawing backend");
        let img = image::RgbaImage::from_raw(s.width(), s.height(), s.as_bytes().to_vec()).unwrap();
        let view =
            i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "App::panel-view")
                .next()
                .expect("the panel");
        let x = (view.absolute_position().x as u32).saturating_sub(8);
        let panel = image::imageops::crop_imm(&img, x, 0, img.width() - x, img.height());
        panel
            .to_image()
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    };
    let hover = |title: &str| {
        let (at, size) = header_reset(&app, title);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(
                at.x + size.width / 2.0,
                at.y + size.height / 2.0,
            ),
        });
        slint::platform::update_timers_and_animations();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
        slint::platform::update_timers_and_animations();
    };
    let away = || {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(5.0, 300.0),
        });
        app.set_panel_scroll(0.0);
    };
    for theme in ["Charcoal", "Light"] {
        app.global::<crate::Theme>().set_name(theme.into());
        let t = theme.to_lowercase();
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        away();
        shot(&format!("develop-{t}-rest"));
        hover("LightSection");
        shot(&format!("develop-{t}-hover"));
        away();

        app.set_panel_tab("Masks".into());
        app.invoke_tab_changed("Masks".into());
        app.invoke_target_changed(1);
        away();
        shot(&format!("masks-{t}-rest"));
        hover("LightSection");
        shot(&format!("masks-{t}-hover"));

        app.set_panel_tab("Crop".into());
        app.invoke_tab_changed("Crop".into());
        away();
        shot(&format!("crop-{t}-rest"));
        hover("CropSection");
        shot(&format!("crop-{t}-hover"));
        away();
    }

    // The narrowest panel, in French, whose titles run longest.
    app.global::<crate::Theme>().set_name("Charcoal".into());
    slint::select_bundled_translation("fr").expect("French is bundled");
    app.set_right_size(280.0);
    app.set_panel_tab("Develop".into());
    app.invoke_tab_changed("Develop".into());
    away();
    shot("fr-280-develop");
    app.set_panel_scroll(-400.0);
    shot("fr-280-develop-lower");
    app.set_panel_tab("Masks".into());
    app.invoke_tab_changed("Masks".into());
    app.invoke_target_changed(1);
    app.set_collapsed_mask(true);
    away();
    app.set_panel_scroll(-500.0);
    shot("fr-280-masks");
    slint::select_bundled_translation("").unwrap();
}

#[test]
fn the_tool_strips_dots_follow_the_panel() {
    use slint::Model;
    let dots = |app: &App| app.get_develop_tool_dots().iter().collect::<Vec<_>>();
    let mut edit = Edit::default();
    edit.geometry.angle = 3.0;
    let (app, _state) = open_with(edit);
    assert_eq!(dots(&app), [false, true, false, false, false, false]);
    app.set_exposure(0.5);
    app.invoke_view_changed();
    assert_eq!(dots(&app), [true, true, false, false, false, false]);
    // A move on the Effects tab lights its dot alone.
    app.set_halation_amount(0.3);
    app.invoke_develop_changed();
    assert_eq!(dots(&app), [true, true, false, false, true, false]);
    // The film switched on lights the Film tab's.
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    assert_eq!(dots(&app), [true, true, false, false, true, true]);
    app.invoke_select(1);
    assert_eq!(dots(&app), [false; 6]);
}

/// An edit with a mask and a retouch patch, and nothing else.
fn masked_and_retouched() -> Edit {
    let mut edit = Edit::default();
    edit.adjustments.push(Adjustment {
        id: 1,
        name: "Sky".into(),
        ..Adjustment::default()
    });
    edit.retouch.patches.push(greycard_edit::retouch::Patch {
        id: 1,
        points: vec![[0.5, 0.5]],
        radius: 0.05,
        ..Default::default()
    });
    edit
}

/// A click on the Library grid's cell for `row`, the sheet laid out.
fn click_cell(app: &App, row: usize) {
    app.invoke_grid_range(0.0, 773.0, 8, 0.0);
    crate::testing::settle(app);
    slint::platform::update_timers_and_animations();
    let cell = crate::testing::keyed(app, "GridSheet::cell", row)
        .and_then(|c| c.query_descendants().match_id("GridSheet::ct").find_first())
        .expect("the cell on the sheet");
    let (at, size) = (cell.absolute_position(), cell.size());
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// Develop on a frame with masks and patches, to the grid, another
/// frame opened in Cull, to the grid, back to the first and D: the
/// strip's dots are the first frame's, not the one culled's.
#[test]
fn the_tool_strips_dots_are_the_frames_after_a_visit_to_cull() {
    use crate::testing::press;
    use slint::Model;
    let dots = |app: &App| app.get_develop_tool_dots().iter().collect::<Vec<_>>();
    let (app, state) = open_with(masked_and_retouched());
    let lit = [false, false, true, true, false, false];
    assert_eq!(dots(&app), lit);
    press(&app, "g");
    assert!(app.get_grid_open());
    click_cell(&app, 1);
    assert_eq!(state.borrow().current, Some(1));
    // The Library's Loupe on it: Cull.
    press(&app, "e");
    assert!(state.borrow().culling.cull.is_some(), "opened in Cull");
    press(&app, "g");
    click_cell(&app, 0);
    assert_eq!(state.borrow().current, Some(0));
    press(&app, "d");
    assert!(state.borrow().culling.cull.is_none(), "in Develop");
    assert_eq!(dots(&app), lit);
}

/// An undo across a mask's and a patch's adding puts their dots out,
/// and a redo lights them again.
#[test]
fn the_tool_strips_dots_follow_an_undo_and_a_redo() {
    use slint::Model;
    let dots = |app: &App| app.get_develop_tool_dots().iter().collect::<Vec<_>>();
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    state.borrow_mut().sidecars[0].record(masked_and_retouched());
    app.invoke_select(0);
    let lit = [false, false, true, true, false, false];
    assert_eq!(dots(&app), lit);
    app.invoke_undo();
    assert_eq!(dots(&app), [false; 6]);
    app.invoke_redo();
    assert_eq!(dots(&app), lit);
}

/// Dispatch a window-level Alt key press or release.
fn alt_key(app: &App, down: bool) {
    window_key(app, slint::platform::Key::Alt, down);
}

/// Dispatch a window-level press or release of `key`.
fn window_key(app: &App, key: slint::platform::Key, down: bool) {
    use slint::platform::WindowEvent;
    let text: slint::SharedString = key.into();
    app.window().dispatch_event(if down {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    });
    slint::platform::update_timers_and_animations();
}

/// Dispatch a left-button press, release, or move at `at`.
fn pointer(app: &App, at: (f32, f32), pressed: Option<bool>) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(at.0, at.1);
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    match pressed {
        Some(true) => app
            .window()
            .dispatch_event(WindowEvent::PointerPressed { position, button }),
        Some(false) => app
            .window()
            .dispatch_event(WindowEvent::PointerReleased { position, button }),
        None => {}
    }
    slint::platform::update_timers_and_animations();
}

/// Holding Alt on a slider shows highlight clipping for Exposure, Highlights,
/// and Whites, and shadow clipping for Shadows, Blacks, and Dehaze. The two
/// Threshold sliders show their sharpening masks, and other sliders show
/// nothing.
#[test]
fn alt_with_a_held_slider_shows_what_it_moves() {
    let (app, _state) = open_with(Edit::default());
    app.set_collapsed_light(false);
    app.set_collapsed_detail(false);
    app.set_collapsed_sharpen(false);
    app.set_sharpen_auto_threshold(false);
    app.set_collapsed_output_sharpen(false);
    // Make the window tall enough to lay out every section without scrolling.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    crate::testing::settle(&app);
    for (section, slider, shows) in [
        ("LightSection", "exposure", AltView::Highlights),
        ("LightSection", "contrast-slider", AltView::None),
        ("LightSection", "highlights-slider", AltView::Highlights),
        ("LightSection", "midtones-slider", AltView::None),
        ("LightSection", "shadows-slider", AltView::Shadows),
        ("LightSection", "whites-slider", AltView::Highlights),
        ("LightSection", "blacks-slider", AltView::Shadows),
        ("DetailSection", "clarity-slider", AltView::None),
        ("DetailSection", "dehaze-slider", AltView::Shadows),
        ("SharpenSection", "threshold-slider", AltView::SharpenMask),
        (
            "OutputSharpenSection",
            "threshold-slider",
            AltView::OutputSharpenMask,
        ),
    ] {
        let (at, size) =
            crate::testing::section_bounds(&app, section, &format!("{section}::{slider}"));
        let p = (at.x + size.width * 0.6, at.y + size.height / 2.0);
        alt_key(&app, true);
        assert_eq!(app.get_alt_view(), AltView::None, "{slider}: Alt alone");
        pointer(&app, p, Some(true));
        assert_eq!(app.get_alt_view(), shows, "{slider}: held");
        pointer(&app, p, Some(false));
        assert_eq!(app.get_alt_view(), AltView::None, "{slider}: released");
        alt_key(&app, false);
    }
}

/// Pressing and releasing Alt mid-drag turns the clipping preview on and off
/// without interrupting the drag.
#[test]
fn alt_in_the_middle_of_a_drag_shows_the_clipping_at_once() {
    let (app, _state) = open_with(Edit::default());
    app.set_collapsed_light(false);
    slint::platform::update_timers_and_animations();
    let (at, size) = crate::testing::section_bounds(&app, "LightSection", "LightSection::exposure");
    let y = at.y + size.height / 2.0;
    let x = at.x + size.width * 0.6;
    pointer(&app, (x, y), Some(true));
    pointer(&app, (x + 20.0, y), None);
    assert_eq!(app.get_alt_view(), AltView::None, "plain drag");
    let moved = app.get_exposure();
    alt_key(&app, true);
    assert_eq!(app.get_alt_view(), AltView::Highlights);
    pointer(&app, (x + 40.0, y), None);
    assert!(app.get_exposure() > moved, "drag continues with Alt held");
    alt_key(&app, false);
    assert_eq!(app.get_alt_view(), AltView::None);
    pointer(&app, (x + 40.0, y), Some(false));
}

/// A click on the RGB histogram that slips a few pixels changes nothing and
/// records no step; past the dead zone the drag starts from its edge, with
/// no jump, and goes on inside it.
#[test]
fn a_click_on_the_histogram_moves_no_tone() {
    let (app, state) = open_with(Edit::default());
    app.set_scope("RGB".into());
    slint::platform::update_timers_and_animations();
    let (at, size) = crate::testing::by_id(&app, "PanelHead::scope-box");
    let (x, y) = (at.x + size.width * 0.5, at.y + size.height / 2.0);
    let before = steps(&state);
    for off in [3.0, -3.0] {
        pointer(&app, (x, y), Some(true));
        pointer(&app, (x + off, y), None);
        assert_eq!(app.get_exposure(), 0.0, "{off} px");
        pointer(&app, (x + off, y), Some(false));
    }
    save(&app, &state);
    assert_eq!(steps(&state), before, "no step");

    pointer(&app, (x, y), Some(true));
    pointer(&app, (x + 5.0, y), None);
    let first = app.get_exposure();
    assert!(
        first > 0.0 && first < 8.0 / size.width,
        "a pixel past the zone moves it a pixel's worth, not {first}"
    );
    pointer(&app, (x + 2.0, y), None);
    assert!(app.get_exposure() < 0.0, "back past where it started");
    pointer(&app, (x + 2.0, y), Some(false));
}

/// Shift moves a tone a tenth as far on the RGB histogram. When Shift
/// changes mid-drag, the tone carries on from where it is.
#[test]
fn shift_makes_a_histogram_drag_fine() {
    let (app, _state) = open_with(Edit::default());
    app.set_scope("RGB".into());
    slint::platform::update_timers_and_animations();
    let (at, size) = crate::testing::by_id(&app, "PanelHead::scope-box");
    let (x, y) = (at.x + size.width * 0.5, at.y + size.height / 2.0);
    // One twentieth of the width is 0.2 EV plain, or 0.02 EV with Shift.
    let step = size.width * 0.05;
    let shift = |down| window_key(&app, slint::platform::Key::Shift, down);
    let mut seen = Vec::new();
    shift(true);
    pointer(&app, (x, y), Some(true));
    pointer(&app, (x + 4.0 + 2.0 * step, y), None);
    seen.push(app.get_exposure());
    shift(false);
    pointer(&app, (x + 4.0 + 2.0 * step, y), None);
    seen.push(app.get_exposure());
    pointer(&app, (x + 4.0 + 3.0 * step, y), None);
    seen.push(app.get_exposure());
    shift(true);
    pointer(&app, (x + 4.0 + 4.0 * step, y), None);
    seen.push(app.get_exposure());
    // Let go ahead of the assertions: the window's keys must not
    // outlive a failed test.
    shift(false);
    pointer(&app, (x + 4.0 + 4.0 * step, y), Some(false));

    // Past Shadows' +2 EV limit, Shift fine-tunes back from the limit
    // and not from how far past it the pointer went.
    let sx = at.x + size.width * 0.2;
    let far = sx + 4.0 + size.width * 0.8;
    pointer(&app, (sx, y), Some(true));
    pointer(&app, (far, y), None);
    let limit = app.get_shadows();
    shift(true);
    pointer(&app, (far - step, y), None);
    let backed = app.get_shadows();
    shift(false);
    pointer(&app, (far - step, y), Some(false));

    // Shift pressed inside the dead zone counts from the zone's edge,
    // and Blacks takes the same tenth of its own range.
    let bx = at.x + size.width * 0.05;
    pointer(&app, (bx, y), Some(true));
    pointer(&app, (bx + 2.0, y), None);
    shift(true);
    pointer(&app, (bx + 4.0 + size.width * 0.5, y), None);
    let blacks = app.get_blacks();
    shift(false);
    pointer(&app, (bx + 4.0 + size.width * 0.5, y), Some(false));

    for (got, want) in seen.iter().zip([0.04, 0.04, 0.24, 0.26]) {
        assert!((got - want).abs() < 0.005, "{seen:?}");
    }
    assert_eq!(limit, 2.0);
    assert!(
        (backed - 1.98).abs() < 0.005,
        "back from the limit: {backed}"
    );
    assert!((blacks - 0.03).abs() < 0.002, "blacks: {blacks}");
}

/// Dragging the RGB histogram moves the tone zone it starts on, keeps
/// `SliderHold` held for one history step, and supports the Alt clipping
/// preview even after a panel button had focus. Right-button drags, masked
/// edits, and drags with LIGHT turned off do nothing.
#[test]
fn a_drag_on_the_histogram_moves_the_tone_it_starts_on() {
    let (app, _state) = open_with(Edit::default());
    app.set_scope("RGB".into());
    slint::platform::update_timers_and_animations();
    let (at, size) = crate::testing::by_id(&app, "PanelHead::scope-box");
    let y = at.y + size.height / 2.0;
    let held = || app.global::<crate::SliderHold>().get_held();
    let read = || {
        [
            app.get_blacks(),
            app.get_shadows(),
            app.get_exposure(),
            app.get_highlights(),
            app.get_whites(),
        ]
    };
    for (tone, from, shows, want) in [
        (0, 0.05, AltView::Shadows, 0.06),
        (1, 0.2, AltView::Shadows, 0.4),
        (2, 0.5, AltView::Highlights, 0.4),
        (3, 0.8, AltView::Highlights, 0.4),
        (4, 0.95, AltView::Highlights, -0.4),
    ] {
        let before = read();
        let x = at.x + size.width * from;
        // Past the dead zone, a tenth of the width.
        let to = x + (size.width * 0.1 + 4.0) * if want < 0.0 { -1.0 } else { 1.0 };
        pointer(&app, (x, y), Some(true));
        assert!(held(), "SliderHold stays active during drag");
        pointer(&app, (to, y), None);
        alt_key(&app, true);
        assert_eq!(app.get_alt_view(), shows, "tone {tone}");
        alt_key(&app, false);
        assert_eq!(
            app.get_alt_view(),
            AltView::None,
            "tone {tone}: Alt released"
        );
        pointer(&app, (to, y), Some(false));
        assert!(!held());
        for (i, (now, was)) in read().into_iter().zip(before).enumerate() {
            let want = if i == tone { was + want } else { was };
            assert!(
                (now - want).abs() < 0.005,
                "tone {tone}: {i} at {now}, expected {want}"
            );
        }
    }
    // Releasing Alt during a histogram drag still clears the overlay after a
    // panel button held keyboard focus, even though buttons have no
    // key-released handler.
    let (ub, us) = crate::testing::by_id(&app, "PanelHead::undo-button");
    click(&app, ub.x + us.width / 2.0, ub.y + us.height / 2.0);
    let x = at.x + size.width * 0.5;
    pointer(&app, (x, y), Some(true));
    alt_key(&app, true);
    assert_eq!(app.get_alt_view(), AltView::Highlights);
    alt_key(&app, false);
    assert_eq!(
        app.get_alt_view(),
        AltView::None,
        "Alt release heard after button focus"
    );
    pointer(&app, (x, y), Some(false));
    // Right-button drag on the histogram does not adjust tones.
    {
        use slint::platform::{PointerEventButton, WindowEvent};
        let before = read();
        let p0 = slint::LogicalPosition::new(x, y);
        let p1 = slint::LogicalPosition::new(x + 40.0, y);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: p0 });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position: p0,
            button: PointerEventButton::Right,
        });
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: p1 });
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position: p1,
            button: PointerEventButton::Right,
        });
        slint::platform::update_timers_and_animations();
        assert_eq!(read(), before, "right-drag ignored");
    }
    // Inactive when a mask is selected or LIGHT is disabled.
    for (target, light) in [(1, true), (0, false)] {
        app.set_target(target);
        app.set_light_enabled(light);
        slint::platform::update_timers_and_animations();
        let before = read();
        crate::testing::drag(&app, &[(x, y), (x + 40.0, y)]);
        assert_eq!(read(), before, "target {target}, LIGHT {light}");
    }
}
