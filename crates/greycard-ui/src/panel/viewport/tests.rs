use super::*;
use std::cell::Cell;
use std::sync::Arc;

use greycard_core::raw::{Orientation, RawFrame};
use greycard_edit::{Edit, WhiteBalance};

use crate::capture::{LightroomStep, RawTherapeeStep, Shown};
use crate::testing::{click, window};

/// A point of the camera's picture standing in, under random turns,
/// mirrors, straightening, keystones, crops, and camera frames, cut
/// or not, lands within a pixel of the same source point on the
/// develop's frame wherever the frame holds it.
#[test]
fn a_stand_ins_point_lands_on_the_same_source_point() {
    use crate::owners::{Stood, StoodView};
    use greycard_edit::geometry::Crop;
    let mut seed = 12345u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32
    };
    let (sw, sh) = (6000.0f32, 4000.0f32);
    for i in 0..2000 {
        let g = Geometry {
            turns: (rnd() * 4.0) as u8 % 4,
            flip: rnd() < 0.5,
            angle: if i % 3 == 0 {
                0.0
            } else {
                (rnd() - 0.5) * 20.0
            },
            vertical: if i % 4 == 0 {
                (rnd() - 0.5) * 60.0
            } else {
                0.0
            },
            horizontal: if i % 5 == 0 {
                (rnd() - 0.5) * 30.0
            } else {
                0.0
            },
            crop: (rnd() < 0.5).then(|| {
                let (w, h) = (0.2 + rnd() * 0.5, 0.2 + rnd() * 0.5);
                Crop {
                    x: rnd() * (1.0 - w),
                    y: rnd() * (1.0 - h),
                    w,
                    h,
                }
            }),
            ..Geometry::default()
        };
        let camera = (rnd() < 0.5).then_some(Crop {
            x: 0.0625,
            y: 0.0,
            w: 0.875,
            h: 1.0,
        });
        let cut = rnd() < 0.5;
        let frame = g.frame(sw, sh, camera);
        let plain = Geometry {
            turns: g.turns,
            flip: g.flip,
            ..Geometry::default()
        };
        let whole = plain.frame(sw, sh, camera.filter(|_| cut));
        let at = (rnd(), rnd());
        let stood = StoodView {
            generation: 1,
            zoom: 1.0,
            named: true,
            at,
            width: whole.size.0,
            shows: Stood::Camera { cut },
        };
        let (zoom, c) = stood_onto(&stood, &g, (sw, sh), &frame, camera);
        assert!(zoom == 1.0 && c.0.is_finite() && c.1.is_finite(), "{i}");
        let inside = c.0 > 0.0 && c.0 < frame.size.0 && c.1 > 0.0 && c.1 < frame.size.1;
        if inside {
            let on = (
                whole.origin.0 + at.0 * whole.size.0,
                whole.origin.1 + at.1 * whole.size.1,
            );
            let want = plain.to_source(on, sw, sh);
            let got = g.to_source((c.0 + frame.origin.0, c.1 + frame.origin.1), sw, sh);
            let miss = ((got.0 - want.0).powi(2) + (got.1 - want.1).powi(2)).sqrt();
            assert!(miss < 1.0, "case {i}: {miss} px off");
        }
    }
}

fn press_key(app: &App, text: &str) {
    use slint::platform::WindowEvent;
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
}

/// The pointer on the picture, so the keys reach the editor.
fn over_picture(app: &App) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(600.0, 400.0),
        });
}

/// The color pick's sample: 5 to start, the droppers' own 5x5, a
/// size it does not offer read as that, and the one chosen kept
/// in the settings.
#[test]
fn the_pick_sample_starts_at_five_and_is_kept_in_the_settings() {
    let app = window(1);
    assert_eq!(app.get_range_sample(), 5);
    assert_eq!(SAMPLE_SIZES.map(sample_reach), [2, 5, 10, 20]);
    assert_eq!((sample_size(7), sample_size(41)), (5, 41));
    app.set_range_sample(21);
    assert_eq!(crate::panel::startup::remember(&app).range_sample, 21);
}

/// The vectorscope's circle sits square in the middle of its box,
/// and the shot's lines fold away while it shows, so the sections
/// below move only by what the two heights differ; switching back
/// brings the lines back and the sections to where they were.
#[test]
fn the_vectorscope_folds_the_shot_away_and_back() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    // The options, as the startup gives them, and a shot's lines.
    let names: Vec<slint::SharedString> =
        scope::Scope::ALL.iter().map(|s| s.name().into()).collect();
    app.set_scopes(slint::ModelRc::new(slint::VecModel::from(names)));
    app.set_shot_camera("Body and lens".into());
    app.set_shot_exposure("1/250 s".into());
    app.set_shot_size("6000 x 4000".into());
    let bounds = |id: &str| {
        let e = ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("no {id}"));
        (e.absolute_position(), e.size())
    };
    let choose = |name: &str| {
        crate::testing::click_segment(&app, "PanelHead::scope-row", name);
        assert_eq!(app.get_scope(), name, "the click chose {name}");
    };
    // The shot's exposure line, which says the test's "1/250 s".
    let shot = || {
        let n = crate::testing::count_id(&app, "PanelHead::shot-exposure-text");
        if n > 0 {
            assert_eq!(
                crate::testing::label_of(&app, "PanelHead::shot-exposure-text"),
                "1/250 s"
            );
        }
        n
    };
    for from in ["RGB", "Wave"] {
        choose(from);
        let (_, before) = bounds("PanelHead::scope-box");
        let top = bounds("App::panel-view").0.y;
        assert_eq!(shot(), 1, "{from}: the shot's lines");

        choose("Vector");
        assert_eq!(shot(), 0, "folded under the vectorscope");
        let (box_at, box_size) = bounds("PanelHead::scope-box");
        let (plot_at, plot_size) = bounds("PanelHead::scope-plot");
        assert_eq!(box_size.height, 180.0);
        assert_eq!((plot_size.width, plot_size.height), (180.0, 180.0));
        let left = plot_at.x - box_at.x;
        let right = box_at.x + box_size.width - (plot_at.x + plot_size.width);
        assert!((left - right).abs() <= 0.5, "centered: {left} and {right}");
        // Four 14 px lines (the time's kept when empty), a 6 px
        // spacer, and 2 px of net spacing fold away.
        let moved = bounds("App::panel-view").0.y - top;
        assert_eq!(
            moved,
            180.0 - before.height - (4.0 * 14.0 + 6.0 + 2.0),
            "from {from}"
        );

        choose(from);
        assert_eq!(shot(), 1, "{from}: the lines back");
        assert_eq!(bounds("App::panel-view").0.y, top, "{from}: back in place");
    }
}

/// Library's Loupe heads its panel with the photo's card, and the head
/// over it says the file's name and the shot's lines no second time.
/// Develop's head keeps them, with no card under it.
#[test]
fn the_loupes_panel_says_the_files_name_once() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_shot_exposure("1/250 s".into());
    app.set_file_name("A.NEF".into());
    app.set_culling(false);
    let count = |id: &str| crate::testing::count_id(&app, id);
    app.set_panel_tab("Develop".into());
    crate::testing::settle(&app);
    assert_eq!(count("PanelHead::file-text"), 1, "Develop's head names it");
    assert_eq!(count("PanelHead::shot-exposure-text"), 1);
    assert_eq!(count("App::loupe-card"), 0);
    for culling in [false, true] {
        app.set_culling(culling);
        app.set_panel_tab("Cull".into());
        crate::testing::settle(&app);
        assert_eq!(count("App::loupe-card"), 1, "the Loupe's card");
        assert_eq!(count("PanelHead::file-text"), 0, "said by the card alone");
        assert_eq!(count("PanelHead::shot-exposure-text"), 0);
        assert_eq!(
            count("PanelHead::undo-button"),
            1,
            "the head's buttons stay"
        );
    }
}

/// Develop's Info card is one line, the exposure. A click opens it to
/// the file's name and the size, tells the window so the state is
/// kept, and the card beside Library's grid and the Loupe's open with
/// it.
#[test]
fn develops_info_card_is_one_line_and_its_click_is_told() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_shot_exposure("1/250 s".into());
    app.set_shot_size("6000 x 4000".into());
    app.set_file_name("A.NEF".into());
    app.set_culling(false);
    app.set_panel_tab("Info".into());
    crate::testing::settle(&app);
    let told = Rc::new(std::cell::Cell::new(0));
    app.on_info_toggled({
        let told = told.clone();
        move || told.set(told.get() + 1)
    });
    assert_eq!(crate::testing::count_id(&app, "App::develop-card"), 1);
    assert_eq!(crate::testing::label_of(&app, "PhotoCard::card"), "1/250 s");
    assert_eq!(crate::testing::count_id(&app, "PhotoCard::file-text"), 0);
    assert!(!app.get_info_expanded());
    crate::testing::click_id(&app, "PhotoCard::card");
    crate::testing::settle(&app);
    assert!(app.get_info_expanded());
    assert_eq!(told.get(), 1, "the click is told once");
    assert_eq!(crate::testing::count_id(&app, "PhotoCard::file-text"), 1);
    app.set_panel_tab("Cull".into());
    crate::testing::settle(&app);
    assert!(app.get_info_expanded(), "the Loupe's card opens with it");
    crate::testing::click_id(&app, "PhotoCard::card");
    assert!(!app.get_info_expanded());
    assert_eq!(told.get(), 2);
}

/// The open card is as tall with no size as with one, in the Loupe, where
/// Camera JPEG has none, and in Develop, where it comes with the develop:
/// the panel under it stays where it is (issue 595).
#[test]
fn the_info_card_keeps_its_height_with_no_size() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_file_name("A.RAF".into());
    app.set_shot_camera("Fujifilm X-T5".into());
    app.set_shot_exposure("1/250 s".into());
    app.set_shot_time("2026-07-25 10:08:05".into());
    app.set_info_expanded(true);
    app.set_culling(false);
    let height = |size: &str| {
        app.set_shot_size(size.into());
        crate::testing::settle(&app);
        let card =
            i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "PhotoCard::card")
                .next()
                .expect("the card");
        crate::testing::bounds_of(&card).1.height
    };
    for tab in ["Cull", "Info"] {
        app.set_panel_tab(tab.into());
        let developed = height("7728 \u{d7} 5152 \u{b7} 40 MP");
        assert_eq!(height(""), developed, "{tab}");
    }
}

/// The card opened shows the camera's style on a line of its own, and
/// no line for a frame with none, in Develop's Info and in the Loupe.
#[test]
fn the_info_card_shows_the_cameras_style_where_there_is_one() {
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_file_name("A.RAF".into());
    app.set_shot_camera("Fujifilm X-T5".into());
    app.set_shot_exposure("1/250 s".into());
    app.set_info_expanded(true);
    app.set_culling(false);
    let shown = || {
        crate::testing::settle(&app);
        crate::testing::count_id(&app, "PhotoCard::style-text")
    };
    for tab in ["Info", "Cull"] {
        app.set_panel_tab(tab.into());
        app.set_shot_style("".into());
        assert_eq!(shown(), 0, "{tab}: no style, no line");
        app.set_shot_style("Classic Chrome".into());
        assert_eq!(shown(), 1, "{tab}");
        assert_eq!(
            crate::testing::label_of(&app, "PhotoCard::style-text"),
            "Classic Chrome"
        );
        let settings = || crate::testing::count_id(&app, "PhotoCard::settings-text");
        assert_eq!(settings(), 0, "{tab}: nothing set, no line");
        app.set_shot_settings("DR400, Color +2".into());
        crate::testing::settle(&app);
        assert_eq!(settings(), 1, "{tab}");
        app.set_shot_settings("".into());
        let taking = || crate::testing::count_id(&app, "PhotoCard::taking-text");
        assert_eq!(taking(), 0, "{tab}: nothing said, no line");
        app.set_shot_taking("Spot metering".into());
        crate::testing::settle(&app);
        assert_eq!(taking(), 1, "{tab}");
        app.set_shot_taking("".into());
    }
}

#[test]
fn the_proof_badge_is_hidden_with_the_proof_off() {
    let app = window(1);
    assert_eq!(app.get_proof_badge(), "");
}

#[test]
fn s_over_the_picture_shows_the_badge_with_the_profiles_name() {
    let app = window(1);
    over_picture(&app);
    app.set_proof_profile("Display P3".into());
    press_key(&app, "s");
    assert!(app.get_proofing());
    assert_eq!(app.get_proof_badge(), "Proof: Display P3");
    press_key(&app, "s");
    assert_eq!(app.get_proof_badge(), "");
}

#[test]
fn a_profile_file_is_named_by_its_stem() {
    let app = window(1);
    assert_eq!(app.get_proof_badge(), "");
    set_proof_file(&app, "/somewhere/Fogra39 coated.icc");
    app.set_proof_profile("File".into());
    app.set_proofing(true);
    assert_eq!(app.get_proof_badge(), "Proof: Fogra39 coated");
}

#[test]
fn the_badge_says_gamut_only_with_the_warning_on() {
    let app = window(1);
    app.set_proof_profile("sRGB".into());
    app.set_proofing(true);
    assert!(!app.get_gamut_warning(), "off until switched on");
    assert_eq!(app.get_proof_badge(), "Proof: sRGB");
    app.set_gamut_warning(true);
    assert_eq!(app.get_proof_badge(), "Proof: sRGB \u{b7} gamut");
}

#[test]
fn a_click_on_the_badge_turns_the_proof_off() {
    let app = window(1);
    app.set_proof_profile("sRGB".into());
    app.set_proofing(true);
    let changed = Rc::new(Cell::new(0));
    {
        let changed = changed.clone();
        app.on_proof_changed(move || changed.set(changed.get() + 1));
    }
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    click(&app, base.x + 20.0, base.y + 20.0);
    assert!(!app.get_proofing());
    assert_eq!(app.get_proof_badge(), "");
    assert_eq!(changed.get(), 1, "the engine is told");
}

#[test]
fn the_badge_is_hidden_in_culling_with_the_proof_on() {
    let app = window(1);
    app.set_proofing(true);
    assert_ne!(app.get_proof_badge(), "");
    app.set_culling(true);
    assert_eq!(app.get_proof_badge(), "");
}

/// A pick with a single-shot dropper (White, Range, Defringe) does
/// not zoom: the press puts the dropper down and, for these three,
/// lets go of `picking` right there — which used to leave the
/// release reading as a plain click, since it read `picking` fresh
/// rather than remembering the press. Stands in for
/// `viewport::install`'s own wiring of `pick_pressed`'s "Range"
/// arm (`app.invoke_stop_placing()` before the release), which
/// needs a developed picture on a real device to drive for real;
/// this drives the same pointer-event routing the `.slint` side
/// does, through the compiled window, with no GPU behind it.
#[test]
fn a_pick_with_a_single_shot_dropper_does_not_zoom() {
    let app = window(1);
    app.set_picking("Range".into());
    let zoomed = Rc::new(Cell::new(false));
    {
        let zoomed = zoomed.clone();
        app.on_toggle_zoom(move |_, _| zoomed.set(true));
    }
    {
        let app_weak = app.as_weak();
        app.on_pick_pressed(move |_, _| {
            let app = app_weak.upgrade().unwrap();
            // As the "Range" dropper's own press does: read the
            // color under the pointer (faked, here, as moving the
            // hue) and let go of `picking` on the press itself.
            app.set_range_hue(200.0);
            app.set_picking("".into());
        });
    }
    click(&app, 600.0, 400.0);
    assert!(!zoomed.get(), "a pick must not zoom the view");
    assert_eq!(app.get_range_hue(), 200.0, "the hue moved");
}

/// The mixer's dropper is one pick: the release that ends the
/// press (and any drag after it) puts the dropper down, so the
/// cursor is the hand again; its button and Esc put it down
/// before a pick. Drives the installed callbacks; the press itself
/// needs a developed picture to sample, so the test stands in for
/// it with what the press leaves behind.
#[test]
fn a_pick_puts_the_mixer_dropper_down() {
    let app = window(1);
    let (state, _worker) = crate::testing::retouch_state(&app);

    app.invoke_pick_started("Mixer".into());
    assert_eq!(app.get_picking(), "Mixer", "the button puts it in hand");
    state.borrow_mut().develop.picking = Some(Picking::Mixer {
        band: 2,
        hue0: 0.0,
        sat0: 0.0,
        at: (10.0, 10.0),
    });
    app.invoke_pick_dragged(30.0, 0.0);
    assert!(app.get_mixer_hue() > 0.0, "the drag moved the band");
    app.invoke_pick_released();
    assert_eq!(app.get_picking(), "", "the pick put the dropper down");
    assert!(state.borrow().develop.picking.is_none());

    // Its button again, before a pick, takes it back.
    app.invoke_pick_started("Mixer".into());
    app.invoke_pick_started("Mixer".into());
    assert_eq!(app.get_picking(), "");

    // And Esc.
    app.invoke_pick_started("Mixer".into());
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert_eq!(app.get_picking(), "");

    // The Curve's dropper is a point a click and stays in hand.
    app.invoke_pick_started("Curve".into());
    state.borrow_mut().develop.picking = Some(Picking::Curve {
        channel: Channel::Rgb,
        index: 0,
        y0: 0.5,
        at: 10.0,
    });
    app.invoke_pick_released();
    assert_eq!(app.get_picking(), "Curve", "a curve pick leaves it in hand");
}

/// A pick of the Negative base before the dropper's own develop
/// lands reads nothing: the pick asked for the scan with the
/// conversion off, and until that develop is up the texture is the
/// converted picture — a C-41 base sampled off it came back
/// blue-highest, which no clear film is. The pick waits, and the
/// base it would have written stays unwritten.
#[test]
fn a_negative_pick_before_its_develop_lands_reads_nothing() {
    use crate::panel::startup::land_pending;
    use crate::worker::{FillReport, LearnedReport};

    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_negative_enabled(true);
    app.set_negative_film_type("color-negative".into());
    app.set_negative_exposure(1.5);
    // The converted picture up: the develop the section asks for,
    // landed and on the GPU.
    crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    land_pending(&mut state.borrow_mut(), &app);
    assert!(
        dropper_reads_develop(&state.borrow()),
        "the converted develop is the picture on screen"
    );
    let base_before = (
        app.get_negative_base_r(),
        app.get_negative_base_g(),
        app.get_negative_base_b(),
    );
    // Taking the dropper up asks for the scan with the conversion
    // off at once, not after the sliders' rest: the generation
    // rises here, with no develop landed behind it.
    let asked = state.borrow().develop.generation;
    app.invoke_pick_started("Negative".into());
    assert_eq!(app.get_picking(), "Negative", "the dropper is in hand");
    assert!(
        state.borrow().develop.generation > asked,
        "the dropper's develop went at once"
    );
    // A pick now, before that develop lands, reads nothing: the
    // texture is still the converted picture.
    app.invoke_pick_pressed(30.0, 20.0);
    assert_eq!(
        app.get_status().as_str(),
        "negative: wait for the develop",
        "the pick waits"
    );
    assert_eq!(
        (
            app.get_negative_base_r(),
            app.get_negative_base_g(),
            app.get_negative_base_b(),
        ),
        base_before,
        "no base from the converted picture"
    );
    // The dropper's develop landed: the pick may read now. There
    // is no GPU behind this window, so the sample itself reads
    // nothing and the base stays as it was; the gate opening is
    // what this half shows.
    crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    land_pending(&mut state.borrow_mut(), &app);
    assert!(dropper_develop_current(&state.borrow(), "Negative"));
    app.invoke_pick_pressed(30.0, 20.0);
    assert_eq!(
        (
            app.get_negative_base_r(),
            app.get_negative_base_g(),
            app.get_negative_base_b(),
        ),
        base_before,
        "no GPU behind this window, so no sample"
    );
    // The landing put the dropper's hint back, and the pick that
    // went through left it there: a gated pick would have said
    // "wait for the develop" instead.
    assert_eq!(
        app.get_status().as_str(),
        "click clear unexposed film; Esc to finish",
        "the pick went through"
    );
}

/// A pick while another develop is still asked for and not yet
/// sent waits too: the debounce holds it back, and the generation
/// has not risen for it yet, so the picture on screen is the one
/// before the move.
#[test]
fn a_negative_pick_waits_while_a_later_develop_is_still_asked_for() {
    use crate::panel::startup::land_pending;
    use crate::worker::{FillReport, LearnedReport};

    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_negative_enabled(true);
    app.set_negative_film_type("color-negative".into());
    app.set_negative_exposure(1.5);
    crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    land_pending(&mut state.borrow_mut(), &app);
    app.invoke_pick_started("Negative".into());
    crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    land_pending(&mut state.borrow_mut(), &app);
    assert!(dropper_develop_current(&state.borrow(), "Negative"));
    // A move on the panel asks for another develop, still held
    // back by the debounce: the pick waits for it.
    let asked = state.borrow().develop.generation;
    app.set_exposure(0.8);
    app.invoke_develop_changed();
    assert!(
        state.borrow().develop.debounce.running(),
        "the move is still asked for"
    );
    app.invoke_pick_pressed(30.0, 20.0);
    assert_eq!(
        app.get_status().as_str(),
        "negative: wait for the develop",
        "the pick waits for the asked-for develop"
    );
    // The debounce fires, the develop goes, and once it lands the
    // pick may read again.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::DEBOUNCE_MS + 50,
    ));
    assert!(
        state.borrow().develop.generation > asked,
        "the asked-for develop went"
    );
    crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    land_pending(&mut state.borrow_mut(), &app);
    assert!(dropper_develop_current(&state.borrow(), "Negative"));
    app.invoke_pick_pressed(30.0, 20.0);
    assert_eq!(
        app.get_status().as_str(),
        "click clear unexposed film; Esc to finish",
        "the pick went through, and the hint is back"
    );
}

/// A pick of the Negative base reads the scan, not the conversion:
/// the converted picture is blue, the scan orange, and the base
/// the pick writes is the scan's. Skipped without a GPU to sample.
#[test]
fn a_negative_pick_samples_the_scan_not_the_conversion() {
    use crate::render::Renderer;

    let Some((device, queue)) = greycard_viewport::testing::device("negative_base") else {
        return;
    };
    let (app, state, _worker) = hover_frame(1.0);
    let (w, h) = (192usize, 128usize);
    // The converted picture, blue as the crow frame's base came
    // back; then the scan with the conversion off, orange as the
    // film is.
    let converted = [0.19f32, 0.21, 0.33];
    let scan = [0.30f32, 0.12, 0.05];
    let upload = |renderer: &mut Renderer, color: [f32; 3]| {
        renderer.upload(&greycard_render::halves::Halves::from_image(
            &greycard_core::image::WorkingImage {
                width: w,
                height: h,
                data: color.repeat(w * h),
            },
            None,
        ));
    };
    let mut renderer = Renderer::new(&device, &queue);
    upload(&mut renderer, converted);
    {
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(renderer);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.source_size = (w as u32, h as u32);
        st.develop.image_size = (w as u32, h as u32);
        st.develop.center = (w as f32 / 2.0, h as f32 / 2.0);
    }
    // The device goes with the test, even a failing one, not with
    // the thread's last timer.
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    app.set_negative_enabled(true);
    app.set_negative_film_type("color-negative".into());
    app.set_negative_exposure(1.5);
    let base_before = (
        app.get_negative_base_r(),
        app.get_negative_base_g(),
        app.get_negative_base_b(),
    );
    // Taking the dropper up asks for the scan with the conversion
    // off at once. A pick now reads the converted picture still
    // on screen, so it waits and the base stays unwritten.
    let asked = state.borrow().develop.generation;
    app.invoke_pick_started("Negative".into());
    assert_eq!(app.get_picking(), "Negative", "the dropper is in hand");
    assert!(
        state.borrow().develop.generation > asked,
        "the dropper's develop went at once"
    );
    let (mx, my) = view_middle(&app);
    app.invoke_pick_pressed(mx, my);
    assert_eq!(
        app.get_status().as_str(),
        "negative: wait for the develop",
        "the pick waits"
    );
    assert_eq!(
        (
            app.get_negative_base_r(),
            app.get_negative_base_g(),
            app.get_negative_base_b(),
        ),
        base_before,
        "no base from the converted picture"
    );
    // The dropper's develop landed: the texture is the scan now,
    // and the pick reads the film's base off it, red-highest.
    let landed = state.borrow().develop.generation;
    state.borrow_mut().develop.drawn_generation = landed;
    upload(
        state
            .borrow_mut()
            .develop
            .renderer
            .as_mut()
            .expect("the renderer is up"),
        scan,
    );
    app.invoke_pick_pressed(mx, my);
    assert_eq!(
        app.get_negative_base_source(),
        "sampled",
        "the pick wrote a sampled base"
    );
    assert!(
        app.get_negative_base_r() > app.get_negative_base_g()
            && app.get_negative_base_g() > app.get_negative_base_b(),
        "the base is red-highest: {:?}",
        (
            app.get_negative_base_r(),
            app.get_negative_base_g(),
            app.get_negative_base_b(),
        )
    );
    assert!(
        (app.get_negative_base_r() - scan[0]).abs() < 0.02
            && (app.get_negative_base_g() - scan[1]).abs() < 0.02
            && (app.get_negative_base_b() - scan[2]).abs() < 0.02,
        "the base is the scan's: {:?}",
        (
            app.get_negative_base_r(),
            app.get_negative_base_g(),
            app.get_negative_base_b(),
        )
    );
    // Putting the dropper down develops again, the conversion
    // back on.
    let restored = state.borrow().develop.generation;
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::DEBOUNCE_MS + 50,
    ));
    assert!(
        state.borrow().develop.generation > restored,
        "the restore develop went"
    );
}

/// A Defringe pick asks for no develop of its own: the Center
/// slider moved, but the pass is off while the dropper is out, so
/// the move changes no pixel and the next pick reads the same
/// picture. Skipped without a GPU to sample.
#[test]
fn a_defringe_pick_does_not_block_the_next_one() {
    use crate::panel::startup::land_pending;
    use crate::render::Renderer;
    use crate::worker::{FillReport, LearnedReport};

    let Some((device, queue)) = greycard_viewport::testing::device("defringe_repeat") else {
        return;
    };
    let (app, state, _worker) = hover_frame(1.0);
    let (w, h) = (192usize, 128usize);
    app.set_lens_defringe_radius(2.0);
    app.set_lens_defringe_purple_center(0.0);
    app.set_lens_defringe_green_center(130.0);
    // Taking the dropper up asks for the pass's input at once. A
    // pick now reads the picture still on screen, so it waits.
    let asked = state.borrow().develop.generation;
    app.invoke_pick_started("Defringe".into());
    assert_eq!(app.get_picking(), "Defringe", "the dropper is in hand");
    assert!(
        state.borrow().develop.generation > asked,
        "the dropper's develop went at once"
    );
    let (mx, my) = view_middle(&app);
    app.invoke_pick_pressed(mx, my);
    assert_eq!(
        app.get_status().as_str(),
        "defringe: wait for the develop",
        "the pick waits"
    );
    // The dropper's develop landed: the pass's input is up.
    crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    land_pending(&mut state.borrow_mut(), &app);
    assert!(dropper_develop_current(&state.borrow(), "Defringe"));
    // A fringe at the middle: a purple pixel on grey, seven
    // pixels a side, so the 5x5 mean reads it pure and the wider
    // mean mostly the grey around it.
    let mut data = [0.5f32, 0.5, 0.5].repeat(w * h);
    for y in 61..68 {
        for x in 93..100 {
            let i = (y * w + x) * 3;
            data[i] = 0.6;
            data[i + 1] = 0.4;
            data[i + 2] = 0.8;
        }
    }
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&greycard_render::halves::Halves::from_image(
        &greycard_core::image::WorkingImage {
            width: w,
            height: h,
            data,
        },
        None,
    ));
    {
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(renderer);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.source_size = (w as u32, h as u32);
        st.develop.image_size = (w as u32, h as u32);
        st.develop.center = (w as f32 / 2.0, h as f32 / 2.0);
    }
    // The device goes with the test, even a failing one, not with
    // the thread's last timer.
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    // The first pick finds the purple fringe and centers the
    // purple window on it; the green window is untouched.
    app.invoke_pick_pressed(mx, my);
    assert_ne!(
        app.get_lens_defringe_purple_center(),
        0.0,
        "the pick found the fringe"
    );
    assert_eq!(
        app.get_lens_defringe_green_center(),
        130.0,
        "the green window is untouched"
    );
    // No develop was asked for by that pick: the generation
    // stands, and the pick after it reads at once.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::DEBOUNCE_MS + 50,
    ));
    assert_eq!(
        state.borrow().develop.generation,
        asked + 1,
        "the pick asked for no develop"
    );
    app.invoke_pick_pressed(mx, my);
    assert_eq!(
        app.get_status().as_str(),
        "defringe is off while picking; zoom to 1:1 and click a fringe; Esc to finish",
        "the next pick went through"
    );
}

/// A frame change while a dropper is out opens the new frame as the
/// dropper sees it: the conversion and what acts on the positive off for the
/// Negative dropper, the defringe off for the Defringe one, so the picture it lands is the
/// scan the pick reads off. Opens go through `open_job` or the
/// reread, and both develop it that way, so this covers the frame
/// change, the cull switch, and the lenses reopen alike.
#[test]
fn an_open_while_a_dropper_is_out_develops_the_scan() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let mut edit = Edit::default();
    edit.negative.enabled = true;
    edit.lens.defringe = true;
    // The Negative dropper out: the open develops the scan, the
    // conversion off, and without what acts on the positive after
    // the stage, the defringe among it.
    app.set_picking("Negative".into());
    let job = crate::panel::browser::open_job(&mut state.borrow_mut(), &app, 0, edit.clone());
    let crate::worker::Job::Open { edit: sent, .. } = job else {
        panic!("an open");
    };
    assert!(!sent.negative.enabled, "the open develops the scan");
    assert!(
        !sent.lens.defringe,
        "the defringe acts on the positive, so the scan develops without it"
    );
    // The Defringe dropper out: the open develops with the pass off.
    app.set_picking("Defringe".into());
    let job = crate::panel::browser::open_job(&mut state.borrow_mut(), &app, 0, edit.clone());
    let crate::worker::Job::Open { edit: sent, .. } = job else {
        panic!("an open");
    };
    assert!(
        sent.negative.enabled,
        "the conversion is not the Defringe dropper's"
    );
    assert!(!sent.lens.defringe, "the open develops with the pass off");
    // No dropper out: the open develops the edit as it is.
    app.set_picking("".into());
    let job = crate::panel::browser::open_job(&mut state.borrow_mut(), &app, 0, edit.clone());
    let crate::worker::Job::Open { edit: sent, .. } = job else {
        panic!("an open");
    };
    assert!(
        sent.negative.enabled && sent.lens.defringe,
        "no dropper out: the open is the edit"
    );
}

/// The vignette's Pick center: its button takes the tool up and puts it
/// back, a press off the picture sets nothing and leaves it in hand,
/// and one on it centers the vignette there, as a fraction of the crop,
/// and puts the tool down. The section's reset takes it to the middle.
#[test]
fn pick_center_centers_the_vignette_on_the_press() {
    const BUTTON: &str = "VignetteSection::pick-center-button";
    let (app, state, _worker) = hover_frame(1.0);
    let read = || {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, None).vignette.center
    };
    app.set_collapsed_vignette(false);
    crate::testing::click_panel_tab(&app, "Effects");
    assert_eq!(read(), greycard_edit::vignette::MIDDLE);
    crate::testing::click_id(&app, BUTTON);
    assert_eq!(app.get_picking(), "Vignette");
    crate::testing::click_id(&app, BUTTON);
    assert_eq!(app.get_picking(), "", "the button again puts it back");

    // A crop of the middle quarter, small in the view.
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(0.25);
    app.set_geo_crop_y(0.25);
    app.set_geo_crop_w(0.5);
    app.set_geo_crop_h(0.5);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.1;
        st.develop.center = (1500.0, 1000.0);
    }
    crate::testing::click_id(&app, BUTTON);
    app.invoke_pick_pressed(2.0, 2.0);
    assert_eq!(read(), greycard_edit::vignette::MIDDLE, "the grey");
    assert_eq!(app.get_picking(), "Vignette", "still in hand");

    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let (mx, my) = view_middle(&app);
    let (x, y) = (mx + 60.0, my - 30.0);
    let want = view_to_frame(&state.borrow(), &app, x, y)
        .expect("on the picture")
        .0;
    assert!((want.0 - 0.7).abs() < 0.01 && (want.1 - 0.35).abs() < 0.01);
    crate::testing::click(&app, base.x + x, base.y + y);
    let got = read();
    assert!(
        (got[0] - want.0).abs() < 1e-3 && (got[1] - want.1).abs() < 1e-3,
        "{got:?}, not {want:?}"
    );
    assert_eq!(app.get_picking(), "", "the pick put the tool down");

    // Shown on the panel from an edit, it reads back as it was.
    let mut edit = state.borrow().develop.edit.clone();
    edit.vignette.center = [0.2, 0.8];
    crate::panel::edit::show_edit(&state.borrow(), &edit, &app, None);
    assert_eq!(read(), [0.2, 0.8]);
    app.invoke_section_reset("vignette".into());
    assert_eq!(read(), greycard_edit::vignette::MIDDLE);
}

/// The pointer over the picture reaches the state, from the
/// `.slint` side's own report of it, and leaving takes the color
/// under it off the scope. The color itself needs an analysis
/// read back from a real device (`render::tests`).
#[test]
fn the_readout_follows_the_pointer_and_goes_with_it() {
    let app = window(1);
    let (state, _worker) = crate::testing::retouch_state(&app);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(600.0, 400.0),
        });
    slint::platform::update_timers_and_animations();
    // In the viewport's own pixels, as the droppers' presses are:
    // the left pane's width in from the window's.
    let hover = state.borrow().develop.hover;
    assert!(hover.is_some_and(|(x, _)| x < 600.0), "{hover:?}");
    // Nothing to read yet, so nothing shown.
    assert_eq!(app.get_scope_readout(), "");
    // A diagonal move within the view, its one report of both.
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(640.0, 430.0),
        });
    slint::platform::update_timers_and_animations();
    let (x0, y0) = hover.unwrap();
    let moved = state.borrow().develop.hover;
    assert_eq!(moved, Some((x0 + 40.0, y0 + 30.0)));

    app.set_scope_readout("R 1  G 2  B 3  L 2".into());
    app.set_scope_marks(ModelRc::new(VecModel::from(vec![ScopeMark {
        x: 0.5,
        y: 0.5,
        channel: 0,
    }])));
    app.invoke_view_hovered(false, 600.0, 400.0);
    assert_eq!(state.borrow().develop.hover, None);
    assert_eq!(app.get_scope_readout(), "");
    assert_eq!(app.get_scope_marks().row_count(), 0);
}

/// A window at `scale` with frame 0 open and its own develop of
/// 6000 by 4000 on the GPU, at the fit: the state `view_to_frame`
/// and the readout measure by. Nothing is drawn.
fn hover_frame(scale: f32) -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    hover_frames(scale, 1)
}

/// [`hover_frame`] over a folder of `count` frames, the first open.
fn hover_frames(scale: f32, count: usize) -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let app = window(count);
    if scale != 1.0 {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
    }
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(count));
    hover_open(&app, &state, 0);
    (app, state, worker)
}

/// Frame `i` opened and shown as [`hover_frame`] has it.
fn hover_open(app: &App, state: &Rc<Shared>, i: i32) {
    app.invoke_select(i);
    app.set_placeholder(false);
    {
        let mut st = state.borrow_mut();
        st.develop.held = None;
        st.develop.peek = None;
        st.develop.shown_size = (6000, 4000);
        st.develop.source_size = (6000, 4000);
        st.develop.shown_turn = Some((0, current_turn(&st)));
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
        st.develop.zoom = 0.0;
    }
}

/// A Ctrl-click on a frame of one color with a wheel in hand sets
/// that wheel's hue to the color's as shown, at its own strength,
/// and zooms nothing; Ctrl+Shift the complement. Esc puts the
/// wheel down, and so does a control of another section, and a
/// Ctrl-click then sets no hue. Skipped without a GPU to sample.
#[test]
fn a_ctrl_click_with_a_wheel_in_hand_takes_the_hue_there() {
    use crate::render::Renderer;
    use slint::platform::{Key, WindowEvent};
    let Some((device, queue)) = greycard_viewport::testing::device("wheel_pick") else {
        return;
    };
    let (app, state, _worker) = hover_frame(1.0);
    let (w, h) = (192usize, 128usize);
    let color = [0.30f32, 0.12, 0.05];
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&greycard_render::halves::Halves::from_image(
        &greycard_core::image::WorkingImage {
            width: w,
            height: h,
            data: color.repeat(w * h),
        },
        None,
    ));
    {
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(renderer);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.source_size = (w as u32, h as u32);
        st.develop.image_size = (w as u32, h as u32);
        st.develop.center = (w as f32 / 2.0, h as f32 / 2.0);
    }
    // The device goes with the test, even a failing one, not with
    // the thread's last timer.
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    // The color's hue with the wheels out: the same however far
    // the wheel in hand already pushes it.
    let want = wheel_pick(&mut state.borrow_mut(), &app, color).0;
    let shown = || pick_stages(&mut state.borrow_mut(), &app, color).shown_hue;
    // The view's middle, in the window.
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let (mx, my) = view_middle(&app);
    let at = (base.x + mx, base.y + my);
    let ctrl_click = |shift: bool| {
        let key = |k: Key, down: bool| {
            let text: slint::SharedString = k.into();
            app.window().dispatch_event(if down {
                WindowEvent::KeyPressed { text }
            } else {
                WindowEvent::KeyReleased { text }
            });
        };
        key(Key::Control, true);
        if shift {
            key(Key::Shift, true);
        }
        click(&app, at.0, at.1);
        if shift {
            key(Key::Shift, false);
        }
        key(Key::Control, false);
    };
    let near = |a: f32, b: f32| ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs() < 1.0;
    let wheel = |app: &App| {
        let hues = crate::panel::color::grade_values(app.get_grade_hues());
        let sats = crate::panel::color::grade_values(app.get_grade_saturations());
        (hues[1], sats[1])
    };

    // The mid-tones wheel pressed right of its center: in hand, at
    // a hue of 0 and some strength.
    app.invoke_grade_press(1, 0.8, 0.5, false, false);
    app.invoke_grade_release();
    assert_eq!(app.get_wheel_hand(), 1);
    let (_, strength) = wheel(&app);
    assert!(strength > 0.0);
    assert!(!near(shown(), want), "the wheel pushes the color shown");
    ctrl_click(false);
    let (hue, kept) = wheel(&app);
    assert!(near(hue, want), "{hue} for {want}");
    assert_eq!(kept, strength, "at its own strength");
    assert_eq!(state.borrow().develop.zoom, 0.0, "no zoom");
    // Again on the same spot, the wheel now pushing toward it: the
    // same hue, not the pushed one.
    ctrl_click(false);
    assert!(near(wheel(&app).0, want), "the pick does not chase itself");
    ctrl_click(true);
    let hue = wheel(&app).0;
    assert!(near(hue, want + 180.0), "the complement: {hue} for {want}");

    // The tint's ring likewise.
    app.invoke_tint_press(0.8, 0.5, false, false);
    app.invoke_tint_release();
    assert_eq!(app.get_wheel_hand(), crate::panel::color::TINT_HAND);
    ctrl_click(false);
    assert!(near(app.get_tint_hue(), want), "{want}");
    // At nothing, the pick gives it an amount, the color's chroma
    // over its reference.
    app.set_tint_amount(0.0);
    ctrl_click(false);
    let chroma = wheel_pick(&mut state.borrow_mut(), &app, color).1;
    assert!(chroma > 0.0, "a colored frame");
    let amount = app.get_tint_amount();
    assert!(amount > 0.0, "the pick shows");
    assert!(
        (amount - (chroma / 0.1).min(1.0)).abs() < 1e-5,
        "{amount} for {chroma}"
    );

    // Esc puts it down: a Ctrl-click sets nothing.
    crate::testing::press(&app, Key::Escape);
    assert_eq!(app.get_wheel_hand(), -1);
    let was = app.get_tint_hue();
    app.set_tint_hue(10.0);
    ctrl_click(false);
    assert_eq!(app.get_tint_hue(), 10.0, "nothing in hand");
    app.set_tint_hue(was);

    // Another section's control puts it down too.
    app.invoke_grade_press(1, 0.8, 0.5, false, false);
    app.invoke_grade_release();
    assert_eq!(app.get_wheel_hand(), 1);
    app.set_exposure(0.5);
    app.invoke_view_changed();
    assert_eq!(app.get_wheel_hand(), -1, "the exposure moved");
}

/// What the worker is told the view shows: the whole frame at the
/// fit, at its zoom; the view's own rectangle about the center at 1:1
/// and at 200%, at either scale factor, held to the frame; and nothing
/// for a develop held from another frame. Told again only when it has
/// changed.
#[test]
fn the_worker_is_told_what_the_view_shows() {
    for scale in [1.0f32, 2.0] {
        let (app, state, worker) = hover_frame(scale);
        let (vw, vh) = (app.get_view_width() as f32, app.get_view_height() as f32);
        let tell = || {
            let mut st = state.borrow_mut();
            let zoom = effective_zoom(&st, vw as u32, vh as u32);
            tell_seen(&mut st, &app, zoom, &worker);
            worker.seen()
        };
        let near = |got: [f32; 4], want: [f32; 4], what: &str| {
            assert!(
                got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4),
                "{what} at {scale}: {got:?}, not {want:?}"
            );
        };
        let fit = tell().expect("told at the fit");
        near(fit.rect, [0.0, 0.0, 1.0, 1.0], "the fit");
        assert!((fit.zoom - (vw / 6000.0).min(vh / 4000.0)).abs() < 1e-4);
        for zoom in [1.0f32, 2.0] {
            {
                let mut st = state.borrow_mut();
                st.develop.zoom = zoom;
                st.develop.center = (1000.0, 1500.0);
            }
            let close = tell().expect("told close up");
            assert_eq!(close.zoom, zoom);
            let (hw, hh) = (vw / zoom / 2.0, vh / zoom / 2.0);
            // About the center as drawn, on the view's pixel grid.
            let (cx, cy) = drawn_center(&state.borrow(), vw as u32, vh as u32);
            near(
                close.rect,
                [
                    ((cx - hw) / 6000.0).max(0.0),
                    ((cy - hh) / 4000.0).max(0.0),
                    (cx + hw) / 6000.0,
                    (cy + hh) / 4000.0,
                ],
                "close up",
            );
        }
        // Told once: a second tell with nothing changed says nothing,
        // so the worker keeps what it was told even when it is reset.
        worker.set_seen(None);
        assert_eq!(tell(), None, "not told again");
        state.borrow_mut().develop.center = (1200.0, 1500.0);
        assert!(tell().is_some(), "a pan is told");
        state.borrow_mut().develop.held = Some(Edit::default());
        assert_eq!(tell(), None, "a held develop shows another frame");
    }
}

/// The view's middle, logical pixels.
fn view_middle(app: &App) -> (f32, f32) {
    let scale = app.window().scale_factor();
    (
        app.get_view_width() as f32 / scale / 2.0,
        app.get_view_height() as f32 / scale / 2.0,
    )
}

/// The hand over a tool in hand: with the heal brush, or a mask's
/// shape waiting for its drag, Shift held makes a drag on the
/// picture pan it and lay down nothing, and the tool is still in
/// hand after. Space held does the same, its zoom kept for a tap.
#[test]
fn shift_or_space_held_over_a_tool_pans_rather_than_paints() {
    use crate::testing::drag;
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let key = |text: slint::SharedString, down: bool| {
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    let shift = |down: bool| key(Key::Shift.into(), down);
    let space = |down: bool| key(" ".into(), down);
    let patches = || state.borrow().develop.edit.retouch.patches.len();
    let center = || state.borrow().develop.center;
    let path = [(600.0, 400.0), (620.0, 400.0), (680.0, 420.0)];

    app.invoke_retouch_toggled("Heal".into());
    let before = center();
    shift(true);
    drag(&app, &path);
    shift(false);
    assert_eq!(patches(), 0, "no stroke under the hand");
    assert_ne!(center(), before, "the drag panned");
    assert_eq!(app.get_retouch_mode(), "Heal", "the brush is still in hand");
    // Let go of, the brush paints again, and pans nothing.
    let before = center();
    drag(&app, &path);
    assert_eq!(patches(), 1, "the stroke");
    assert_eq!(center(), before);

    // Space held: a pan, and no zoom at its release.
    let before = center();
    space(true);
    drag(&app, &path);
    space(false);
    assert_eq!(patches(), 1);
    assert_ne!(center(), before);
    assert_eq!(
        state.borrow().develop.zoom,
        1.0,
        "a hold that panned does not zoom"
    );
    // A tap still zooms.
    space(true);
    space(false);
    assert_eq!(state.borrow().develop.zoom, 0.0, "a tap goes to Fit");
    app.invoke_retouch_toggled("Heal".into());
    assert_eq!(app.get_retouch_mode(), "");

    // A Linear in hand, waiting for the drag that places it: Space
    // pans, and Shift holds the shape instead, placed on a step.
    state.borrow_mut().develop.zoom = 1.0;
    crate::testing::linear_in_hand(&app);
    assert_eq!(app.get_placing(), "Linear");
    let before = center();
    space(true);
    drag(&app, &path);
    space(false);
    assert_ne!(center(), before);
    assert_eq!(app.get_placing(), "Linear", "still in hand");
    assert!(
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .is_empty(),
        "nothing placed"
    );
    let before = center();
    shift(true);
    drag(&app, &path);
    shift(false);
    assert_eq!(center(), before, "no pan");
    let st = state.borrow();
    let greycard_edit::mask::Shape::Linear {
        from,
        to,
        curvature: 0.0,
    } = st.develop.edit.adjustments[0].mask.components[0].shape
    else {
        panic!("a linear placed")
    };
    let a = (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees();
    assert!((a - 15.0).abs() < 1e-3, "on the step: {a}");
}

/// With no tool in hand Space zooms at its press, once: held, its
/// repeats do not go in and out. Z the same, and either with Shift.
#[test]
fn space_or_z_held_with_no_tool_zooms_once() {
    use slint::platform::{Key, WindowEvent};
    for (key, shift) in [(" ", false), ("z", false), (" ", true), ("Z", true)] {
        let (app, _state, _worker) = hover_frame(1.0);
        let _shift = shift.then(|| held(&app, Key::Shift));
        let zooms = Rc::new(std::cell::Cell::new(0));
        let n = zooms.clone();
        app.on_zoom_key(move |_| n.set(n.get() + 1));
        let text: slint::SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        assert_eq!(zooms.get(), 1, "{key:?}: at the press");
        for _ in 0..3 {
            app.window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
        }
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        assert_eq!(zooms.get(), 1, "{key:?}: and no more");
    }
}

/// Deleting a shape above a brush in hand slides the shapes after it
/// down one. The brush follows the row chosen, so a stroke lands in
/// the chosen brush and not in the one that slid into its old place.
#[test]
fn deleting_a_shape_keeps_the_brush_with_the_chosen_row() {
    use crate::testing::drag;
    use greycard_edit::mask::Shape;
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let path = [(600.0, 400.0), (620.0, 400.0), (680.0, 420.0)];
    let strokes = || -> Vec<Option<usize>> {
        let st = state.borrow();
        st.develop.edit.adjustments[0]
            .mask
            .components
            .iter()
            .map(|c| match &c.shape {
                Shape::Brush { strokes } => Some(strokes.len()),
                _ => None,
            })
            .collect()
    };
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Linear".into(), "Add".into());
    drag(&app, &path);
    for _ in 0..2 {
        app.set_component(0);
        app.invoke_add_shape("Brush".into(), "Add".into());
        drag(&app, &path);
        app.invoke_stop_placing();
    }
    assert_eq!(strokes(), [None, Some(1), Some(1)]);
    app.invoke_component_changed(1);
    assert_eq!(app.get_placing(), "Brush");
    app.invoke_delete_shape_at(0);
    assert_eq!(
        (app.get_placing(), app.get_component()),
        ("Brush".into(), 0)
    );
    drag(&app, &path);
    assert_eq!(strokes(), [Some(2), Some(1)], "no stroke in the next shape");
    // The last shape deleted leaves the row above it chosen: its brush.
    app.invoke_delete_shape_at(1);
    assert_eq!(
        (app.get_placing(), app.get_component()),
        ("Brush".into(), 0)
    );
    drag(&app, &path);
    assert_eq!(strokes(), [Some(3)]);
}

/// Shift pressed or let go on the window's keys.
fn shift_key(app: &App, down: bool) {
    use slint::platform::{Key, WindowEvent};
    let text: slint::SharedString = Key::Shift.into();
    app.window().dispatch_event(if down {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    });
}

/// The save's wait over: what is painted is recorded, a step of the
/// history each.
fn settle_save() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
    slint::platform::update_timers_and_animations();
}

/// A click at (x, y) in the window with Shift held, then settled.
fn shift_click(app: &App, x: f32, y: f32) {
    shift_key(app, true);
    crate::testing::click(app, x, y);
    shift_key(app, false);
    settle_save();
}

/// Where a click at `p` in the window lands in the picture's units.
fn window_to_source(app: &App, state: &Rc<Shared>, p: (f32, f32)) -> [f32; 2] {
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let st = state.borrow();
    let s = crate::panel::viewport::view_to_source(&st, app, p.0 - base.x, p.1 - base.y);
    [s.0, s.1]
}

/// Whether two runs of points agree to a hair.
fn near(got: &[[f32; 2]], want: &[[f32; 2]]) -> bool {
    got.len() == want.len()
        && got
            .iter()
            .zip(want)
            .all(|(g, w)| (g[0] - w[0]).abs() < 1e-5 && (g[1] - w[1]).abs() < 1e-5)
}

/// Every brush stroke of the first mask, its shapes in order.
fn brush_strokes(state: &Rc<Shared>) -> Vec<greycard_edit::brush::Stroke> {
    let st = state.borrow();
    st.develop.edit.adjustments.first().map_or(Vec::new(), |a| {
        a.mask
            .components
            .iter()
            .flat_map(|c| match &c.shape {
                greycard_edit::mask::Shape::Brush { strokes } => strokes.clone(),
                _ => Vec::new(),
            })
            .collect()
    })
}

/// Shift's click with a brush in hand (issue 177): with no stroke yet
/// since the brush was taken a dab; after one, a straight stroke of
/// two points from its end to the click, with the brush as it is now;
/// another goes on from that one's end; an undo takes the end back to
/// the stroke before; Shift's drag still pans and paints nothing; the
/// brush put down and taken again starts over. The heal brush the
/// same, its patches the strokes.
#[test]
fn a_shift_click_with_a_brush_draws_straight_on_from_the_last_end() {
    use crate::testing::drag;
    use greycard_edit::brush::Op;
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let shift = |down: bool| shift_key(&app, down);
    let settle = settle_save;
    let shift_click = |x: f32, y: f32| shift_click(&app, x, y);
    let source = |p: (f32, f32)| window_to_source(&app, &state, p);
    let strokes = || brush_strokes(&state);
    let center = || state.borrow().develop.center;

    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    shift_click(500.0, 300.0);
    let s = strokes();
    assert_eq!(s.len(), 1, "a dab with no end");
    assert!(near(&s[0].points, &[source((500.0, 300.0))]));

    let path = [(600.0, 400.0), (620.0, 400.0), (680.0, 420.0)];
    drag(&app, &path);
    settle();
    let end = *strokes()[1].points.last().unwrap();
    assert!(near(&[end], &[source(path[2])]));
    app.set_brush_op(Op::Erase.name().into());
    app.set_brush_size(0.07);
    shift_click(800.0, 600.0);
    let s = strokes();
    assert_eq!(s.len(), 3, "a stroke of its own");
    assert!(near(&s[2].points, &[end, source((800.0, 600.0))]));
    assert_eq!(s[2].op, Op::Erase, "the brush as it is now");
    assert!((s[2].radius - 0.07).abs() < 1e-6);
    assert_eq!(center(), (3000.0, 2000.0), "the click pans nothing");

    shift_click(700.0, 250.0);
    let s = strokes();
    assert_eq!(s.len(), 4);
    assert!(
        near(&s[3].points, &[s[2].points[1], source((700.0, 250.0))]),
        "on from the last end"
    );
    assert_eq!(s[3].points[0], s[2].points[1], "exactly");

    app.invoke_undo();
    settle();
    assert_eq!(strokes().len(), 3, "one step a segment");
    shift_click(650.0, 650.0);
    let s = strokes();
    assert_eq!(s.len(), 4);
    assert_eq!(s[3].points[0], s[2].points[1], "the undone segment's start");
    assert!(near(&s[3].points[1..], &[source((650.0, 650.0))]));

    // Shift's drag pans, as before.
    let before = center();
    shift(true);
    drag(&app, &path);
    shift(false);
    assert_eq!(strokes().len(), 4, "no stroke under the hand");
    assert_ne!(center(), before, "the drag panned");

    // Put down and taken again: no end of this brush's own.
    app.invoke_stop_placing();
    app.invoke_component_changed(0);
    assert_eq!(app.get_placing(), "Brush");
    let n = strokes().len();
    shift_click(400.0, 500.0);
    let s = strokes();
    assert_eq!(s.len(), n + 1);
    assert_eq!(s[n].points.len(), 1, "a dab: {:?}", s[n].points);
    app.invoke_stop_placing();

    // The heal brush.
    let patches = || state.borrow().develop.edit.retouch.patches.clone();
    app.set_panel_tab("Retouch".into());
    app.invoke_retouch_toggled("Heal".into());
    shift_click(500.0, 500.0);
    assert_eq!(patches().len(), 1);
    assert!(near(&patches()[0].points, &[source((500.0, 500.0))]));
    shift_click(700.0, 450.0);
    let p = patches();
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].points[0], p[0].points[0]);
    assert!(near(
        &p[1].points,
        &[source((500.0, 500.0)), source((700.0, 450.0))]
    ));
    app.invoke_undo();
    settle();
    assert_eq!(patches().len(), 1);
    shift_click(600.0, 300.0);
    let p = patches();
    assert_eq!(p.len(), 2);
    assert_eq!(
        p[1].points[0], p[0].points[0],
        "after an undo, on from the stroke before"
    );
    assert!(near(&p[1].points[1..], &[source((600.0, 300.0))]));
    app.invoke_retouch_toggled("Heal".into());
    app.invoke_retouch_toggled("Heal".into());
    shift_click(300.0, 300.0);
    assert_eq!(patches()[2].points.len(), 1, "taken again: a dab");

    // The Fill, its strokes painted and waiting.
    app.invoke_retouch_toggled("Heal".into());
    state.borrow_mut().develop.retouching = Some(greycard_edit::retouch::Method::Fill);
    app.set_retouch_mode("Fill".into());
    let fill = || {
        let st = state.borrow();
        (
            crate::panel::painted::len(&st),
            crate::panel::painted::last_points(&st),
        )
    };
    shift_click(400.0, 400.0);
    assert_eq!(fill().0, 1);
    assert!(near(&fill().1, &[source((400.0, 400.0))]), "a dab");
    shift_click(600.0, 450.0);
    let (n, points) = fill();
    assert_eq!(n, 2);
    assert!(near(
        &points,
        &[source((400.0, 400.0)), source((600.0, 450.0))]
    ));
}

/// A brush's Shift click draws on only from a stroke it drew itself:
/// a stroke a redo, or a click on a later row of the history, put back
/// under a brush taken since is not its own, and the click is a dab.
/// So is one after an undo of the brush's only stroke.
#[test]
fn a_shift_click_draws_on_from_no_stroke_a_redo_put_back() {
    use crate::testing::drag;
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let strokes = || brush_strokes(&state);
    let take_brush = || {
        app.invoke_component_changed(0);
        assert_eq!(app.get_placing(), "Brush");
    };
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Brush".into(), "Add".into());
    for k in 0..3 {
        let y = 300.0 + 80.0 * k as f32;
        drag(&app, &[(500.0, y), (540.0, y), (620.0, y + 10.0)]);
        settle_save();
    }
    assert_eq!(strokes().len(), 3);
    app.invoke_stop_placing();
    app.invoke_undo();
    settle_save();
    assert_eq!(strokes().len(), 2);
    take_brush();
    app.invoke_redo();
    settle_save();
    assert_eq!(strokes().len(), 3, "the third stroke back");
    assert_eq!(app.get_placing(), "Brush", "the brush still in hand");
    shift_click(&app, 800.0, 600.0);
    let s = strokes();
    assert_eq!(s.len(), 4);
    assert_eq!(s[3].points.len(), 1, "a dab, not on from the redone stroke");

    // The dab undone: the stroke under it is not this brush's either.
    app.invoke_undo();
    settle_save();
    assert_eq!(strokes().len(), 3);
    shift_click(&app, 700.0, 650.0);
    let s = strokes();
    assert_eq!(s.len(), 4);
    assert_eq!(s[3].points.len(), 1, "after an undo, a dab");

    // A later row of the history clicked, under a brush taken since.
    app.invoke_stop_placing();
    app.invoke_undo();
    settle_save();
    assert_eq!(strokes().len(), 3);
    take_brush();
    app.invoke_history_clicked(0);
    settle_save();
    assert_eq!(strokes().len(), 4, "the newest row");
    assert_eq!(app.get_placing(), "Brush");
    shift_click(&app, 600.0, 500.0);
    let s = strokes();
    assert_eq!(s.len(), 5);
    assert_eq!(s[4].points.len(), 1, "a dab, not on from the row's stroke");
}

/// A repair's session ends with its frame: Heal in hand, another frame
/// opened and the first again without a press between, the next
/// Shift click is a dab. Clone draws on as Heal does, and the Fill put
/// down and taken again starts over.
#[test]
fn a_repair_session_ends_with_the_frame() {
    let (app, state, _worker) = hover_frames(1.0, 2);
    state.borrow_mut().develop.zoom = 1.0;
    let patches = || state.borrow().develop.edit.retouch.patches.clone();
    let source = |p: (f32, f32)| window_to_source(&app, &state, p);
    app.set_panel_tab("Retouch".into());
    app.invoke_retouch_toggled("Heal".into());
    shift_click(&app, 500.0, 500.0);
    assert_eq!(patches().len(), 1);
    hover_open(&app, &state, 1);
    hover_open(&app, &state, 0);
    state.borrow_mut().develop.zoom = 1.0;
    assert_eq!(app.get_retouch_mode(), "Heal", "still in hand");
    assert_eq!(patches().len(), 1, "the frame's patch");
    shift_click(&app, 700.0, 450.0);
    let p = patches();
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].points.len(), 1, "back on the frame: a dab");

    app.invoke_retouch_toggled("Clone".into());
    assert_eq!(app.get_retouch_mode(), "Clone");
    shift_click(&app, 400.0, 300.0);
    shift_click(&app, 600.0, 350.0);
    let p = patches();
    assert_eq!(p.len(), 4);
    assert_eq!(p[2].points.len(), 1, "Clone's first: a dab");
    assert_eq!(p[3].points[0], p[2].points[0], "on from its end");
    assert!(near(
        &p[3].points,
        &[source((400.0, 300.0)), source((600.0, 350.0))]
    ));

    // The Fill: put down by its own toggle, then taken again as the
    // tests take it, its model not here to be offered.
    let fill = greycard_edit::retouch::Method::Fill;
    let take_fill = || {
        state.borrow_mut().develop.retouching = Some(fill);
        app.set_retouch_mode("Fill".into());
    };
    app.invoke_retouch_toggled("Clone".into());
    take_fill();
    shift_click(&app, 400.0, 400.0);
    shift_click(&app, 600.0, 450.0);
    assert_eq!(
        crate::panel::painted::last_points(&state.borrow()).len(),
        2,
        "on from the Fill's last"
    );
    app.invoke_retouch_toggled("Fill".into());
    assert_eq!(app.get_retouch_mode(), "", "put down");
    take_fill();
    shift_click(&app, 300.0, 300.0);
    let st = state.borrow();
    assert_eq!(crate::panel::painted::len(&st), 3);
    assert_eq!(
        crate::panel::painted::last_points(&st).len(),
        1,
        "taken again: a dab"
    );
}

/// Shift's click with a gradient or nothing in hand is what it was: a
/// Linear's or a Radial's click places nothing, and with no tool the
/// click zooms as a plain one does; no straight stroke anywhere.
#[test]
fn a_shift_click_without_a_brush_is_unchanged() {
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    app.set_panel_tab("Masks".into());
    for kind in ["Linear", "Radial"] {
        // A new mask each time: a click placing nothing takes the
        // fresh mask back with it.
        app.invoke_new_mask();
        app.invoke_add_shape(kind.into(), "Add".into());
        assert_eq!(app.get_placing(), kind);
        shift_click(&app, 600.0, 400.0);
        let st = state.borrow();
        assert!(
            st.develop
                .edit
                .adjustments
                .iter()
                .all(|a| a.mask.components.is_empty()),
            "{kind}: a click places nothing"
        );
    }
    app.invoke_stop_placing();
    assert_eq!(app.get_placing(), "");
    shift_click(&app, 600.0, 400.0);
    let shifted = state.borrow().develop.zoom;
    state.borrow_mut().develop.zoom = 1.0;
    click(&app, 600.0, 400.0);
    assert_eq!(state.borrow().develop.zoom, shifted, "as a plain click");
    assert_ne!(shifted, 1.0, "which zooms");
    assert!(brush_strokes(&state).is_empty());
    assert!(state.borrow().develop.edit.retouch.patches.is_empty());
}

/// The middle button pans whatever is in hand: with a mask's
/// brush, or the heal brush, a middle drag pans and lays down
/// nothing, the tool still in hand and painting again after; a
/// left press while the middle pans is nothing either.
#[test]
fn a_middle_drag_pans_under_a_brush_and_leaves_it_in_hand() {
    use crate::testing::{drag, drag_with};
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let middle = PointerEventButton::Middle;
    let center = || state.borrow().develop.center;
    let path = [(600.0, 400.0), (620.0, 400.0), (680.0, 420.0)];
    let strokes = || {
        let st = state.borrow();
        st.develop.edit.adjustments.first().map_or(0, |a| {
            a.mask
                .components
                .iter()
                .map(|c| match &c.shape {
                    greycard_edit::mask::Shape::Brush { strokes } => strokes.len(),
                    _ => 0,
                })
                .sum()
        })
    };

    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    let before = center();
    drag_with(&app, middle, &path);
    assert_ne!(center(), before, "the middle drag panned");
    assert_eq!(strokes(), 0, "and laid no stroke");
    assert_eq!(app.get_placing(), "Brush", "the brush is still in hand");
    let before = center();
    drag(&app, &path);
    assert_eq!(strokes(), 1, "the left drag paints");
    assert_eq!(center(), before, "and pans nothing");

    // A left press and release while the middle pans: no stroke,
    // no point on the last one, and the pan the middle's alone,
    // ended by the left release, which takes the window's hold.
    let points = || {
        let st = state.borrow();
        st.develop.edit.adjustments[0]
            .mask
            .components
            .iter()
            .map(|c| match &c.shape {
                greycard_edit::mask::Shape::Brush { strokes } => {
                    strokes.iter().map(|s| s.points.len()).sum::<usize>()
                }
                _ => 0,
            })
            .sum::<usize>()
    };
    let (was, before) = (points(), center());
    let at = |p: (f32, f32)| slint::LogicalPosition::new(p.0, p.1);
    let left = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved {
            position: at(path[0]),
        },
        WindowEvent::PointerPressed {
            position: at(path[0]),
            button: middle,
        },
        WindowEvent::PointerMoved {
            position: at(path[1]),
        },
        WindowEvent::PointerPressed {
            position: at(path[1]),
            button: left,
        },
        WindowEvent::PointerMoved {
            position: at(path[2]),
        },
        WindowEvent::PointerReleased {
            position: at(path[2]),
            button: left,
        },
        WindowEvent::PointerReleased {
            position: at(path[2]),
            button: middle,
        },
    ] {
        app.window().dispatch_event(event);
    }
    assert_eq!(strokes(), 1, "the left press in a middle pan painted");
    assert_eq!(points(), was, "nor did it add to the last stroke");
    let moved = (path[2].0 - path[0].0, path[2].1 - path[0].1);
    assert_eq!(
        center(),
        (before.0 - moved.0, before.1 - moved.1),
        "the middle's pan alone"
    );
    app.invoke_stop_placing();

    let patches = || state.borrow().develop.edit.retouch.patches.len();
    app.invoke_retouch_toggled("Heal".into());
    let before = center();
    drag_with(&app, middle, &path);
    assert_ne!(center(), before, "the middle drag panned");
    assert_eq!(patches(), 0, "no repair under the middle");
    assert_eq!(app.get_retouch_mode(), "Heal");
    drag(&app, &path);
    assert_eq!(patches(), 1, "the left drag repairs");
}

/// A middle click on the picture goes to 200% there and a second
/// one back to the zoom and the place it came from, fit or not; a
/// middle drag pans and zooms nothing; a left click is still 1:1.
#[test]
fn a_middle_click_toggles_200_percent_and_a_middle_drag_does_not() {
    use crate::testing::{click, click_with, drag_with};
    use slint::platform::PointerEventButton;
    let (app, state, _worker) = hover_frame(1.0);
    let middle = PointerEventButton::Middle;
    let zoom = || state.borrow().develop.zoom;
    let center = || state.borrow().develop.center;
    let (x, y) = view_middle(&app);
    let (x, y) = (x + 100.0, y + 50.0);

    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 2.0, "fit to 200%");
    assert_ne!(center(), (3000.0, 2000.0), "about the point clicked");
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 0.0, "back to fit");
    assert_eq!(center(), (3000.0, 2000.0));

    // From 1:1 somewhere off the middle, and back there.
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = (2000.0, 1500.0);
    }
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 2.0);
    click_with(&app, middle, x, y);
    assert_eq!(
        (zoom(), center()),
        (1.0, (2000.0, 1500.0)),
        "back to 1:1 there"
    );

    // A middle drag pans, and its release zooms nothing.
    let before = center();
    drag_with(&app, middle, &[(x, y), (x + 10.0, y), (x + 60.0, y + 20.0)]);
    assert_eq!(zoom(), 1.0, "no toggle after a drag");
    assert_ne!(center(), before);

    // The left click goes to the Navigator's own zoom, 1:1 until
    // another is chosen.
    state.borrow_mut().develop.zoom = 0.0;
    click(&app, x, y);
    assert_eq!(zoom(), 1.0);
}

/// A click on a fitted picture goes to the Navigator's own zoom, which
/// starts at 1:1: with fresh settings and with a file from before the
/// own zoom was kept, a click is 1:1 as it always was; a file that
/// keeps another level is honored, and the click goes there.
#[test]
fn a_click_on_a_fitted_picture_is_1_1_until_another_level_is_chosen() {
    use crate::testing::click;
    let zoom_after_click = |remembered: Option<crate::settings::Settings>| {
        let (app, state, _worker) = hover_frame(1.0);
        if let Some(remembered) = remembered {
            show_zoom_prefs(&app, &remembered);
        }
        assert_eq!(state.borrow().develop.zoom, 0.0, "opens fitted");
        let (x, y) = view_middle(&app);
        click(&app, x, y);
        (app.get_click_zoom(), state.borrow().develop.zoom)
    };
    assert_eq!(zoom_after_click(None), (1.0, 1.0), "fresh settings");
    let before: crate::settings::Settings = serde_json::from_str(r#"{"mat": false}"#).unwrap();
    assert_eq!(before.user_zoom, None);
    assert_eq!(
        zoom_after_click(Some(before)),
        (1.0, 1.0),
        "a file without one"
    );
    let third: crate::settings::Settings =
        serde_json::from_str(r#"{"user_zoom": 0.33333334}"#).unwrap();
    let (own, zoom) = zoom_after_click(Some(third));
    assert!((own - 1.0 / 3.0).abs() < 1e-6, "kept: {own}");
    assert!((zoom - 1.0 / 3.0).abs() < 1e-6, "clicked to it: {zoom}");
}

/// The middle button held in a left drag holds the line: a linear
/// lands on Shift's step, and a brush's stroke is one straight
/// segment from its press to the release, however the pointer
/// wandered. Released first, the middle ends the stroke there,
/// and the left release after lays nothing more. A later plain
/// stroke is free again.
#[test]
fn the_middle_held_in_a_drag_holds_a_gradient_and_a_stroke_straight() {
    use greycard_edit::mask::Shape;
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker) = hover_frame(1.0);
    let (left, middle) = (PointerEventButton::Left, PointerEventButton::Middle);
    let at = |p: (f32, f32)| slint::LogicalPosition::new(p.0, p.1);
    let send = |events: &[(char, (f32, f32), PointerEventButton)]| {
        for &(kind, p, button) in events {
            let position = at(p);
            app.window().dispatch_event(match kind {
                'm' => WindowEvent::PointerMoved { position },
                'p' => WindowEvent::PointerPressed { position, button },
                _ => WindowEvent::PointerReleased { position, button },
            });
        }
    };
    let (a, b, c, d) = (
        (600.0, 400.0),
        (640.0, 380.0),
        (700.0, 450.0),
        (800.0, 437.0),
    );

    // A linear in hand: the middle pressed partway, the release
    // off any step.
    crate::testing::linear_in_hand(&app);
    assert_eq!(app.get_placing(), "Linear");
    send(&[
        ('m', a, left),
        ('p', a, left),
        ('m', b, left),
        ('p', b, middle),
        ('m', d, left),
        ('r', d, left),
        ('r', d, middle),
    ]);
    assert!(!app.get_place_line(), "let go with the gesture");
    let shape = |k: usize| {
        state.borrow().develop.edit.adjustments[0].mask.components[k]
            .shape
            .clone()
    };
    let Shape::Linear { from, to, .. } = shape(0) else {
        panic!("a linear placed")
    };
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees();
    let r = angle.rem_euclid(15.0);
    assert!(r.min(15.0 - r) < 1e-3, "on Shift's step: {angle}");

    // Another linear, the middle let go first: placed where the
    // middle's release was, on the step, and the left release
    // after it places nothing more.
    crate::testing::linear_in_hand(&app);
    send(&[
        ('m', a, left),
        ('p', a, left),
        ('m', b, left),
        ('p', b, middle),
        ('m', d, left),
        ('r', d, middle),
        ('m', c, left),
        ('r', c, left),
    ]);
    assert_eq!(app.get_placing(), "", "placed and put down");
    let linears: Vec<([f32; 2], [f32; 2])> = state
        .borrow()
        .develop
        .edit
        .adjustments
        .iter()
        .flat_map(|a| a.mask.components.iter())
        .filter_map(|c| match c.shape {
            Shape::Linear { from, to, .. } => Some((from, to)),
            _ => None,
        })
        .collect();
    assert_eq!(linears.len(), 2, "one more, and only one");
    let (from, to) = linears[1];
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees();
    let r = angle.rem_euclid(15.0);
    assert!(r.min(15.0 - r) < 1e-3, "on Shift's step: {angle}");

    // A brush: a wandering stroke, the middle pressed partway.
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    send(&[
        ('m', a, left),
        ('p', a, left),
        ('m', b, left),
        ('m', c, left),
        ('p', c, middle),
        ('m', b, left),
        ('m', d, left),
        ('r', d, left),
        ('r', d, middle),
    ]);
    // The brush placed: the last Brush shape of any mask.
    let strokes = |_: usize| {
        state
            .borrow()
            .develop
            .edit
            .adjustments
            .iter()
            .flat_map(|a| a.mask.components.iter())
            .filter_map(|c| match &c.shape {
                Shape::Brush { strokes } => Some(strokes.clone()),
                _ => None,
            })
            .next_back()
            .expect("a brush")
    };
    let points = |k: usize| strokes(k).last().unwrap().points.clone();
    let view = |p: [f32; 2]| {
        let st = state.borrow();
        source_to_view(&st, &app, p[0], p[1])
    };
    // The view's points are its own; the events', the window's.
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let near = |p: [f32; 2], q: (f32, f32)| {
        let v = view(p);
        (v.0 + base.x - q.0).abs() < 0.5 && (v.1 + base.y - q.1).abs() < 0.5
    };
    let line = points(1);
    assert_eq!(line.len(), 2, "one straight segment: {line:?}");
    assert!(near(line[0], a) && near(line[1], d), "{line:?}");

    // The middle let go first: the stroke ends where it was, and
    // the moves and the left release after it add nothing.
    send(&[
        ('m', a, left),
        ('p', a, left),
        ('m', b, left),
        ('p', b, middle),
        ('m', c, left),
        ('r', c, middle),
        ('m', d, left),
        ('r', d, left),
    ]);
    assert_eq!(strokes(1).len(), 2);
    let line = points(1);
    assert_eq!(line.len(), 2, "{line:?}");
    assert!(
        near(line[0], a) && near(line[1], c),
        "ended at the middle's release: {line:?}"
    );
    assert!(!app.get_place_line());

    // A plain stroke after: free, every point kept.
    send(&[
        ('m', a, left),
        ('p', a, left),
        ('m', b, left),
        ('m', c, left),
        ('m', d, left),
        ('r', d, left),
    ]);
    assert_eq!(strokes(1).len(), 3);
    assert!(points(1).len() > 2, "a free stroke");
    assert_eq!(app.get_placing(), "Brush", "the brush stays in hand");
}

/// With nothing in hand, a left press made while the middle pans
/// drives nothing: the pan is the middle's alone, however the
/// pointer goes after the left press.
#[test]
fn a_left_press_in_a_middle_pan_drives_nothing() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let (left, middle) = (PointerEventButton::Left, PointerEventButton::Middle);
    let at = |x: f32| slint::LogicalPosition::new(x, 400.0);
    let before = state.borrow().develop.center;
    for event in [
        WindowEvent::PointerMoved {
            position: at(600.0),
        },
        WindowEvent::PointerPressed {
            position: at(600.0),
            button: middle,
        },
        WindowEvent::PointerMoved {
            position: at(610.0),
        },
        WindowEvent::PointerPressed {
            position: at(610.0),
            button: left,
        },
        WindowEvent::PointerMoved {
            position: at(620.0),
        },
        WindowEvent::PointerReleased {
            position: at(620.0),
            button: left,
        },
        WindowEvent::PointerMoved {
            position: at(700.0),
        },
        WindowEvent::PointerReleased {
            position: at(700.0),
            button: middle,
        },
    ] {
        app.window().dispatch_event(event);
    }
    let after = state.borrow().develop.center;
    assert_eq!(
        after,
        (before.0 - 20.0, before.1),
        "20 px of the middle's pan"
    );
    assert_eq!(state.borrow().develop.zoom, 1.0, "and no click's zoom");
}

/// A middle drag pans from a mask's handle, a repair's handle, the
/// level, and the guide, and none of them takes the press as its
/// own; a pan whose area goes away mid-drag (a key put the level
/// down) ends, and a hover after it pans nothing.
#[test]
fn a_middle_drag_pans_from_a_handle_the_level_and_the_guide() {
    use crate::Pt;
    use crate::testing::{click, drag_with};
    use slint::platform::{PointerEventButton, WindowEvent};
    use std::cell::Cell;
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    let middle = PointerEventButton::Middle;
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let center = || state.borrow().develop.center;
    let p = (base.x + 500.0, base.y + 300.0);
    let pans = || {
        let before = center();
        drag_with(
            &app,
            middle,
            &[p, (p.0 + 10.0, p.1), (p.0 + 40.0, p.1 + 20.0)],
        );
        center() == (before.0 - 40.0, before.1 - 20.0)
    };
    let took = Rc::new(Cell::new(false));
    let handles = || ModelRc::new(VecModel::from(vec![Pt { x: 500.0, y: 300.0 }]));

    app.set_mask_kind("Linear".into());
    app.set_mask_handles(handles());
    let t = took.clone();
    app.on_mask_grabbed(move |_, _| t.set(true));
    assert!(pans(), "from a mask's handle");
    assert!(!took.get());
    click(&app, p.0, p.1);
    assert!(took.get(), "the handle is there to press");
    app.set_mask_kind("".into());

    took.set(false);
    app.set_retouch_mode("Heal".into());
    app.set_patch_handles(ModelRc::new(VecModel::from(vec![
        Pt { x: 500.0, y: 300.0 },
        Pt { x: 700.0, y: 300.0 },
    ])));
    let t = took.clone();
    app.on_patch_grabbed(move |_| t.set(true));
    assert!(pans(), "from a repair's handle");
    assert!(!took.get());
    click(&app, p.0, p.1);
    assert!(took.get(), "the handle is there to press");
    app.set_retouch_mode("".into());

    took.set(false);
    let t = took.clone();
    app.on_level_end(move |_, _, _, _| t.set(true));
    app.set_level_mode(true);
    assert!(pans(), "from the level");
    assert!(!took.get(), "no level drawn");
    let t = took.clone();
    app.on_guide_stroke(move |_, _, _, _| t.set(true));
    app.set_level_mode(false);
    app.set_guide_mode("Vertical".into());
    assert!(pans(), "from the guide");
    assert!(!took.get(), "no guide drawn");
    app.set_guide_mode("".into());

    // The level taken away mid-pan: its release never comes.
    app.set_level_mode(true);
    let at = |x: f32| slint::LogicalPosition::new(x, p.1);
    for event in [
        WindowEvent::PointerMoved { position: at(p.0) },
        WindowEvent::PointerPressed {
            position: at(p.0),
            button: middle,
        },
        WindowEvent::PointerMoved {
            position: at(p.0 + 20.0),
        },
    ] {
        app.window().dispatch_event(event);
    }
    app.set_level_mode(false);
    let before = center();
    for x in [p.0 + 40.0, p.0 + 80.0] {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
    }
    assert_eq!(center(), before, "a hover after pans nothing");
}

/// The 200% click is the picture's: on the canvas round a fitted
/// picture, or in the compare view, it does nothing. Its memory is
/// the frame's: back on another frame it fits, and any other zoom
/// change between forgets it.
#[test]
fn the_200_percent_click_is_the_pictures_and_its_memory_the_frames() {
    use crate::testing::click_with;
    use slint::platform::PointerEventButton;
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let set = |zoom: f32, center: (f32, f32)| {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.zoom = zoom;
        st.develop.center = center;
    };
    set(0.0, (3000.0, 2000.0));
    let middle = PointerEventButton::Middle;
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let zoom = || state.borrow().develop.zoom;
    let center = || state.borrow().develop.center;
    let (mx, my) = view_middle(&app);
    let (x, y) = (base.x + mx, base.y + my);

    click_with(&app, middle, base.x + 2.0, base.y + 2.0);
    assert_eq!(zoom(), 0.0, "the canvas takes none");

    // From 1:1 on the first frame, 200%; on the second frame, back
    // fits rather than land on the first frame's place.
    set(1.0, (2000.0, 1500.0));
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 2.0);
    app.invoke_select(1);
    set(2.0, (3000.0, 2000.0));
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 0.0, "another frame's memory fits");

    // Any other zoom change forgets it: the wheel at 200% and back.
    set(1.0, (2000.0, 1500.0));
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 2.0);
    app.invoke_zoom(1.25, x - base.x, y - base.y);
    app.invoke_zoom(0.8, x - base.x, y - base.y);
    assert!((zoom() - 2.0).abs() < 1e-3);
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 0.0, "forgotten: fit");
    // A pan at 200% keeps it.
    set(1.0, (2000.0, 1500.0));
    click_with(&app, middle, x, y);
    crate::testing::drag_with(&app, middle, &[(x, y), (x + 10.0, y), (x + 60.0, y)]);
    click_with(&app, middle, x, y);
    assert_eq!((zoom(), center()), (1.0, (2000.0, 1500.0)));
    // A turn between swaps the picture's size: back fits.
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 2.0);
    state.borrow_mut().develop.image_size = (4000, 6000);
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 0.0, "a turned picture's memory fits");
    set(1.0, (2000.0, 1500.0));

    // In the compare view a click is nobody's zoom.
    let mut cull = crate::panel::cull::Cull::new("".into(), 2048);
    cull.compare = 2;
    state.borrow_mut().culling.hold = Some(cull);
    click_with(&app, middle, x, y);
    assert_eq!(zoom(), 1.0, "the compare view takes none");
}

/// Where a click on the picture goes is chosen only from the
/// Navigator's list: a wheel's zoom moves the third button, in this
/// run alone, and never the click, nor what the settings keep. A
/// level picked from the list is the click's, and is kept; a wheel
/// after it leaves it so.
#[test]
fn only_the_navigators_list_moves_where_a_click_goes() {
    use crate::testing::click;
    let (app, state, _worker) = hover_frame(1.0);
    app.set_left_hidden(false);
    crate::testing::settle(&app);
    let zoom = || state.borrow().develop.zoom;
    let (x, y) = view_middle(&app);
    let shown = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        show_zoom_mode(&state.borrow(), &app, vw, vh);
        crate::testing::settle(&app);
    };
    let wheel_then_click = |app: &App| {
        app.invoke_zoom(1.25, x, y);
        let wheeled = zoom();
        assert!(wheeled > 0.0 && (wheeled - 1.0).abs() > 1e-3, "{wheeled}");
        shown();
        // The third button follows the wheel in this run.
        assert_eq!(app.get_zoom_mode(), "custom");
        assert_eq!(
            crate::testing::label_of(app, "NavigatorSection::levels-button"),
            format!("{}%", (wheeled * 1000.0).round() / 10.0)
        );
        app.invoke_reset_view();
        assert_eq!(zoom(), 0.0);
        click(app, x, y);
        zoom()
    };
    assert_eq!(wheel_then_click(&app), 1.0, "fresh: 1:1, not the wheel's");
    let kept = crate::panel::startup::remember(&app);
    assert_eq!(kept.user_zoom, Some(1.0), "the wheel's is not kept");

    // As the settings written open the next run.
    let (again, state_again, _w) = hover_frame(1.0);
    show_zoom_prefs(&again, &kept);
    let (ax, ay) = view_middle(&again);
    click(&again, ax, ay);
    assert_eq!(
        state_again.borrow().develop.zoom,
        1.0,
        "1:1 after a restart"
    );

    // 50% from the list is the click's, and stays through a wheel.
    app.invoke_reset_view();
    app.set_zoom_menu_shown(true);
    for _ in 0..5 {
        crate::testing::press(&app, slint::platform::Key::DownArrow);
    }
    crate::testing::press(&app, slint::platform::Key::Return);
    slint::platform::update_timers_and_animations();
    assert_eq!(zoom(), 0.5, "50% picked");
    app.invoke_reset_view();
    assert_eq!(wheel_then_click(&app), 0.5, "the list's, not the wheel's");
    assert_eq!(crate::panel::startup::remember(&app).user_zoom, Some(0.5));
}

/// Fill is the default view on one frame alone: a compare view and
/// the crop tool fit. Chosen, it is kept in the settings, and read
/// back at the start.
#[test]
fn fill_is_for_one_frame_and_is_kept() {
    let (app, state, _worker) = hover_frame(1.0);
    app.invoke_zoom_fill();
    assert!(fills(&state.borrow()));
    let mut cull = crate::panel::cull::Cull::new("".into(), 2048);
    cull.compare = 2;
    state.borrow_mut().culling.hold = Some(cull);
    assert!(!fills(&state.borrow()), "a compare view fits");
    state.borrow_mut().culling.hold = None;
    assert!(fills(&state.borrow()));

    let mut kept = crate::settings::Settings::default();
    crate::panel::startup::take_state_choices(&mut kept, &state.borrow());
    assert!(kept.zoom_fill, "kept");
    let (again, _state, _w) = hover_frame(1.0);
    assert_eq!(again.get_fit_pref(), "fit");
    show_zoom_prefs(&again, &kept);
    assert_eq!(again.get_fit_pref(), "fill", "read back");
}

/// Under a Straighten, a Shift drag placing a Linear steps its
/// angle as the screen shows it: a near-level drag lands level on
/// the view, which in the picture's own units is tilted.
#[test]
fn a_shift_placed_linear_is_level_on_a_straightened_view() {
    use crate::testing::drag;
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker) = hover_frame(1.0);
    app.set_geo_angle(5.0);
    crate::testing::linear_in_hand(&app);
    assert_eq!(app.get_placing(), "Linear");
    let shift = |down: bool| {
        let text = Key::Shift.into();
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    shift(true);
    drag(&app, &[(600.0, 400.0), (620.0, 400.0), (800.0, 410.0)]);
    shift(false);
    let st = state.borrow();
    let greycard_edit::mask::Shape::Linear {
        from,
        to,
        curvature: 0.0,
    } = st.develop.edit.adjustments[0].mask.components[0].shape
    else {
        panic!("a linear placed")
    };
    let (a, b) = (
        source_to_view(&st, &app, from[0], from[1]),
        source_to_view(&st, &app, to[0], to[1]),
    );
    assert!((a.1 - b.1).abs() < 0.01, "level on the view: {a:?} {b:?}");
    assert!(b.0 - a.0 > 100.0, "{a:?} {b:?}");
    let tilt = (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees();
    assert!(
        (tilt.abs() - 5.0).abs() < 0.01,
        "tilted in the picture: {tilt}"
    );
}

/// A focused repair slider passes Space and Shift on to the
/// window's keys, while their releases stay with the slider: such
/// a key never takes up the hand. Space zooms at once, as it always
/// has from a slider, and the next drag paints.
#[test]
fn a_key_a_slider_passes_on_never_leaves_the_hand_up() {
    use crate::testing::{click, drag, press};
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker) = hover_frame(1.0);
    state.borrow_mut().develop.zoom = 1.0;
    app.invoke_retouch_toggled("Heal".into());
    app.set_panel_tab("Retouch".into());
    let (at, size) = crate::testing::by_id(&app, "RetouchSection::size-slider");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_ne!(
        app.global::<crate::SliderKeys>().get_holder(),
        0,
        "the slider has the keys"
    );
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    press(&app, " ");
    assert_eq!(state.borrow().develop.zoom, 0.0, "the tap zoomed at once");
    drag(&app, &[(600.0, 400.0), (620.0, 400.0), (680.0, 420.0)]);
    assert_eq!(
        state.borrow().develop.edit.retouch.patches.len(),
        1,
        "the drag painted"
    );
}

/// The view onto the frame as the scopes' analysis picture covers
/// it, pure geometry: the middle at the fit is the frame's middle,
/// the grey around the picture is on none of it, and at 1:1 an
/// off-center view, a crop, crop mode's whole plane and a quarter
/// turn (of the edit, or one the develop has yet to catch up with)
/// each give the fraction their arithmetic says, at a scale factor
/// of one and of two.
#[test]
fn the_view_maps_onto_the_frame_the_scopes_cover() {
    for scale in [1.0f32, 2.0] {
        let (app, state, _worker) = hover_frame(scale);
        assert_eq!(app.window().scale_factor(), scale);
        let (mx, my) = view_middle(&app);
        let near = |got: Option<(f32, f32)>, want: (f32, f32), what: &str| {
            let got = got.unwrap_or_else(|| panic!("{what} at {scale}: off the picture"));
            assert!(
                (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4,
                "{what} at {scale}: {got:?}, not {want:?}"
            );
        };
        let at = |x: f32, y: f32| view_to_frame(&state.borrow(), &app, x, y).map(|(at, _)| at);
        // The middle of the frame as drawn, put on the view's pixel
        // grid: under half a view pixel from its own middle.
        let drawn_middle = || {
            let st = state.borrow();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            let c = drawn_center(&st, vw, vh);
            (c.0 / 6000.0, c.1 / 4000.0)
        };
        near(at(mx, my), drawn_middle(), "the fit's middle");

        // Small in the view: grey all about it.
        state.borrow_mut().develop.zoom = 0.05;
        assert_eq!(at(2.0, 2.0), None, "the grey at {scale}");
        near(at(mx, my), drawn_middle(), "the small picture's middle");

        // At 1:1 off the frame's middle: a logical pixel is `scale`
        // of the frame's.
        {
            let mut st = state.borrow_mut();
            st.develop.zoom = 1.0;
            st.develop.center = (1000.0, 500.0);
        }
        // The center as drawn, on the view's pixel grid: half a frame
        // pixel off (1000, 500) where the view's height is odd.
        let (cx, cy) = {
            let (mx, my) = drawn_middle();
            (mx * 6000.0, my * 4000.0)
        };
        let (x, y) = (mx + 30.0, my - 20.0);
        let (dx, dy) = (30.0 * scale, -20.0 * scale);
        near(
            at(x, y),
            ((cx + dx) / 6000.0, (cy + dy) / 4000.0),
            "1:1 off the middle",
        );

        // A crop of the middle quarter: its frame is the crop, and
        // in crop mode the whole plane about it.
        app.set_geo_has_crop(true);
        app.set_geo_crop_x(0.25);
        app.set_geo_crop_y(0.25);
        app.set_geo_crop_w(0.5);
        app.set_geo_crop_h(0.5);
        near(
            at(x, y),
            ((cx + dx) / 3000.0, (cy + dy) / 2000.0),
            "the crop",
        );
        app.set_crop_mode(true);
        near(
            at(x, y),
            ((cx + dx) / 6000.0, (cy + dy) / 4000.0),
            "crop mode's bounds",
        );
        app.set_crop_mode(false);
        app.set_geo_has_crop(false);

        // A quarter turn stands the frame on end, the edit's own
        // and one the develop on the GPU lags by alike.
        let turned = ((1000.0 + dx) / 4000.0, (500.0 + dy) / 6000.0);
        app.set_geo_turns(1);
        near(at(x, y), turned, "the edit's quarter turn");
        app.set_geo_turns(0);
        {
            let mut st = state.borrow_mut();
            let turn = current_turn(&st);
            st.develop.shown_turn = Some((0, (turn + 3) % 4));
        }
        near(at(x, y), turned, "a turn the develop lags by");

        // Not the open frame's own develop: another frame's, or one
        // held while the next develops, which the scopes measure by
        // another edit than the panel's.
        state.borrow_mut().develop.shown_turn = Some((7, 0));
        assert_eq!(at(x, y), None, "another frame's develop");
        {
            let mut st = state.borrow_mut();
            st.develop.shown_turn = Some((0, current_turn(&st)));
            st.develop.held = Some(Edit::default());
        }
        assert_eq!(at(x, y), None, "a held develop");
    }
}

/// The readout and the marks are those of the analysis picture
/// under the pointer; a reading the same as the last leaves the
/// scope be; a zoom under the resting pointer reads the new spot;
/// and the camera's picture standing in, or a held develop, takes
/// them off.
#[test]
fn the_readout_reads_the_spot_under_the_pointer() {
    let (app, state, _worker) = hover_frame(1.0);
    // The analysis picture: red on its left half, blue on its
    // right, all selected.
    let picture: Vec<[u8; 4]> = (0..16 * 8)
        .map(|i| {
            let (r, b) = if i % 16 < 8 { (200, 40) } else { (40, 200) };
            [r, 40, b, 0xff]
        })
        .collect();
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 16,
            height: 8,
            pixels: picture,
        })
    });
    let red = scope::readout([200.0, 40.0, 40.0].map(|c| c / 255.0));
    let blue = scope::readout([40.0, 40.0, 200.0].map(|c| c / 255.0));
    let (mx, my) = view_middle(&app);
    let show = |x: f32, y: f32| {
        let mut st = state.borrow_mut();
        st.develop.hover = Some((x, y));
        show_hover(&mut st, &app);
    };
    // A quarter of the way across the fitted frame: red.
    let fit = effective_zoom(
        &state.borrow(),
        app.get_view_width() as u32,
        app.get_view_height() as u32,
    );
    let quarter = mx - 1500.0 * fit;
    show(quarter, my);
    assert_eq!(app.get_scope_readout(), red.as_str());
    assert_eq!(
        app.get_scope_marks().row_count(),
        4,
        "three channels and the luma"
    );
    assert!(!app.get_scope_marks_outside());

    // A move that reads the same pixel changes nothing shown.
    app.set_scope_readout("left be".into());
    show(quarter + 0.5, my + 0.5);
    assert_eq!(app.get_scope_readout(), "left be");
    state.borrow_mut().develop.hover_shown = None;
    show(quarter, my);
    assert_eq!(app.get_scope_readout(), red.as_str());

    // Zoomed in on the right half with the pointer resting: the
    // spot under it is blue now.
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = (4500.0, 2000.0);
    }
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), blue.as_str());

    // The camera's picture standing in: none of it describes that.
    app.set_placeholder(true);
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), "");
    assert_eq!(app.get_scope_marks().row_count(), 0);
    app.set_placeholder(false);
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), blue.as_str());

    // This frame developed again under the resting pointer: the
    // upload drops the analysis, and what is shown stays until
    // the new one is back, rather than blink.
    let picture = HOVER_PICTURE.with(|p| p.borrow_mut().replace(Default::default()));
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), blue.as_str(), "a re-develop");
    assert_eq!(app.get_scope_marks().row_count(), 4);
    // Not on another scope, whose marks those are not.
    state.borrow_mut().develop.scope = scope::Scope::Vector;
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), "", "another scope");
    state.borrow_mut().develop.scope = scope::Scope::Rgb;
    HOVER_PICTURE.with(|p| *p.borrow_mut() = picture.clone());
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), blue.as_str());

    // A develop held under the last frame's edit: none of it.
    state.borrow_mut().develop.held = Some(Edit::default());
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), "");
    assert_eq!(app.get_scope_marks().row_count(), 0);
    state.borrow_mut().develop.held = None;
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), blue.as_str());

    // A step to another frame, its develop not landed: the one on
    // the GPU is the last frame's, and the readout goes.
    HOVER_PICTURE.with(|p| *p.borrow_mut() = Some(Default::default()));
    state.borrow_mut().develop.shown_turn = Some((7, 0));
    show_hover(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_scope_readout(), "", "a frame step");
    assert_eq!(app.get_scope_marks().row_count(), 0);
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

#[test]
fn pinned_readouts_follow_the_picture_and_are_removed() {
    let (app, state, _worker) = hover_frames(1.0, 2);
    let picture: Vec<[u8; 4]> = (0..16 * 8)
        .map(|i| {
            if i % 16 < 8 {
                [200, 40, 40, 0]
            } else {
                [40, 40, 200, 255]
            }
        })
        .collect();
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 16,
            height: 8,
            pixels: picture,
        })
    });
    let (mx, my) = view_middle(&app);
    let fit = effective_zoom(
        &state.borrow(),
        app.get_view_width() as u32,
        app.get_view_height() as u32,
    );
    app.invoke_readout_add(mx - 1500.0 * fit, my);
    app.invoke_readout_add(mx + 1500.0 * fit, my);
    let rows = app.get_rgb_readouts();
    assert_eq!(rows.row_count(), 2);
    assert_eq!(rows.row_data(0).unwrap().red, "200");
    assert_eq!(rows.row_data(1).unwrap().blue, "200");
    assert_eq!(rows.row_data(0).unwrap().luma, "74");

    // Panning moves the markers; an updated analysis changes their values.
    let before = rows.row_data(0).unwrap().x;
    state.borrow_mut().develop.center.0 += 50.0;
    HOVER_PICTURE.with(|p| {
        p.borrow_mut()
            .as_mut()
            .unwrap()
            .pixels
            .fill([10, 20, 30, 255]);
    });
    show_readouts(&mut state.borrow_mut(), &app);
    let rows = app.get_rgb_readouts();
    assert!(rows.row_data(0).unwrap().x < before);
    assert_eq!(rows.row_data(0).unwrap().red, "10");
    assert_eq!(rows.row_data(1).unwrap().blue, "30");
    app.invoke_readout_remove(0);
    assert_eq!(app.get_rgb_readouts().row_count(), 1);
    app.invoke_readout_remove_all();
    assert_eq!(app.get_rgb_readouts().row_count(), 0);

    app.invoke_readout_add(mx, my);
    assert_eq!(app.get_rgb_readouts().row_count(), 1);
    leaving(&mut state.borrow_mut(), &app, 1);
    assert_eq!(app.get_rgb_readouts().row_count(), 0);
    assert!(state.borrow().develop.readouts.is_empty());
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

#[test]
fn pinned_readouts_match_the_scope_on_texture_at_each_zoom() {
    let (width, height) = (1024usize, 683usize);
    for (scale, zoom, edge) in [
        (1.0, 0.0, false),
        (2.0, 0.0, true),
        (1.0, 1.0, false),
        (1.0, 2.0, false),
    ] {
        let (app, state, _worker) = hover_frame(scale);
        state.borrow_mut().develop.zoom = zoom;
        HOVER_PICTURE.with(|p| {
            *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
                width: width as u32,
                height: height as u32,
                pixels: vec![[40, 50, 60, 255]; width * height],
            })
        });
        let (mx, my) = view_middle(&app);
        let fit = effective_zoom(
            &state.borrow(),
            app.get_view_width() as u32,
            app.get_view_height() as u32,
        );
        let x = if edge {
            mx - 2997.0 * fit / scale
        } else {
            mx + 17.25
        };
        app.invoke_readout_add(x, my + 13.25);
        let row = app.get_rgb_readouts().row_data(0).expect("a visible pin");
        let (u, v, radius) = scope_sample_at(&state.borrow(), &app, row.x, row.y).unwrap();
        let px = ((u * width as f32) as usize).min(width - 1);
        let py = ((v * height as f32) as usize).min(height - 1);
        let reach = (radius * width as f32).round() as usize;
        if edge {
            assert_eq!(px, 0, "the sample touches the frame edge");
        }
        assert_eq!(reach == 0, zoom == 2.0);

        for selected in [false, true] {
            if selected && reach == 0 {
                continue;
            }
            HOVER_PICTURE.with(|p| {
                let mut picture = p.borrow_mut();
                let pixels = &mut picture.as_mut().unwrap().pixels;
                pixels.fill([40, 50, 60, if selected { 0 } else { 255 }]);
                pixels[py * width + px] = [240, 15, 20, if selected { 0 } else { 255 }];
                if selected {
                    pixels[py * width + px + 1] = [20, 200, 30, 255];
                }
            });
            let mut st = state.borrow_mut();
            st.develop.hover = Some((row.x, row.y));
            show_hover(&mut st, &app);
            show_readouts(&mut st, &app);
            let row = app.get_rgb_readouts().row_data(0).unwrap();
            let expected: [u8; 3] = if selected {
                [20, 200, 30]
            } else if reach == 0 {
                [240, 15, 20]
            } else {
                [40, 50, 60]
            };
            assert_eq!(
                app.get_scope_readout(),
                scope::readout(expected.map(|c| f32::from(c) / 255.0)),
                "scale {scale}, zoom {zoom}, selection {selected}"
            );
            assert_eq!(
                format!(
                    "R {}  G {}  B {}  L {}",
                    row.red, row.green, row.blue, row.luma
                ),
                app.get_scope_readout().as_str(),
                "scale {scale}, zoom {zoom}, selection {selected}"
            );
        }
        HOVER_PICTURE.with(|p| p.borrow_mut().take());
    }
}

#[test]
fn pinned_readouts_rotate_with_the_photo() {
    let point = Readout {
        at: (0.2, 0.3),
        turn: 1,
        color: None,
    };
    for (turn, expected) in [
        (1, (0.2, 0.3)),
        (2, (0.7, 0.2)),
        (3, (0.8, 0.7)),
        (0, (0.3, 0.8)),
    ] {
        let got = readout_point(&point, turn);
        assert!((got.0 - expected.0).abs() < 1e-6);
        assert!((got.1 - expected.1).abs() < 1e-6);
    }
}

#[test]
fn dragging_a_pinned_readout_moves_its_sample_without_jumping() {
    use i_slint_backend_testing::ElementHandle;

    let (app, state, _worker) = hover_frame(1.0);
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 2,
            height: 1,
            pixels: vec![[200, 40, 40, 255], [40, 40, 200, 255]],
        })
    });
    let (mx, my) = view_middle(&app);
    let fit = effective_zoom(
        &state.borrow(),
        app.get_view_width() as u32,
        app.get_view_height() as u32,
    );
    app.invoke_readout_add(mx - 1500.0 * fit, my);
    app.invoke_readout_add(mx + 1500.0 * fit, my + 30.0);
    let before = app.get_rgb_readouts().row_data(0).unwrap();
    assert_eq!(before.red, "200");
    let other = app.get_rgb_readouts().row_data(1).unwrap();
    let view = ElementHandle::find_by_element_id(&app, "App::view")
        .next()
        .unwrap();
    let origin = view.absolute_position();
    let start = (origin.x + before.x + 12.0, origin.y + before.y + 12.0);
    let distance = 3000.0 * fit;
    crate::testing::drag(
        &app,
        &[
            start,
            (start.0 + distance / 3.0, start.1),
            (start.0 + distance * 2.0 / 3.0, start.1),
            (start.0 + distance, start.1),
        ],
    );
    let moved = app.get_rgb_readouts().row_data(0).unwrap();
    assert!((moved.x - before.x - distance).abs() < 1.0);
    assert!((moved.y - before.y).abs() < 1.0);
    assert_eq!(moved.red, "40");
    assert_eq!(moved.blue, "200");
    let unchanged = app.get_rgb_readouts().row_data(1).unwrap();
    assert_eq!((unchanged.x, unchanged.y), (other.x, other.y));

    app.invoke_readout_move(0, -100.0, my);
    app.invoke_readout_move(0, f32::NAN, my);
    let after = app.get_rgb_readouts().row_data(0).unwrap();
    assert_eq!((after.x, after.y), (moved.x, moved.y));
    let cross = (origin.x + moved.x, origin.y + moved.y);
    crate::testing::drag(
        &app,
        &[
            cross,
            (cross.0 - distance / 2.0, cross.1),
            (cross.0 - distance, cross.1),
        ],
    );
    let returned = app.get_rgb_readouts().row_data(0).unwrap();
    assert!((returned.x - before.x).abs() < 1.0);
    assert_eq!(returned.red, "200");
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

#[test]
fn pinned_readouts_share_luminance_mode_across_photos_and_fit_their_contents() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton};

    let (app, state, _worker) = hover_frames(1.0, 2);
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 1,
            height: 1,
            pixels: vec![[200, 40, 40, 255]],
        })
    });
    let (x, y) = view_middle(&app);
    app.invoke_readout_add(x - 50.0, y);
    app.invoke_readout_add(x + 50.0, y);
    let card = || {
        ElementHandle::find_by_element_id(&app, "Viewport::readout-card")
            .next()
            .expect("the readout card")
    };
    let full_size = card().size();
    assert!(full_size.width < 52.0, "RGBL card width: {full_size:?}");
    assert!(full_size.height < 76.0, "RGBL card height: {full_size:?}");
    let view = ElementHandle::find_by_element_id(&app, "App::view")
        .next()
        .unwrap();
    let origin = view.absolute_position();
    let choose = |label: &str, crosshair: bool| {
        let row = app.get_rgb_readouts().row_data(0).unwrap();
        let offset = if crosshair { 0.0 } else { 12.0 };
        crate::testing::click_with(
            &app,
            PointerEventButton::Right,
            origin.x + row.x + offset,
            origin.y + row.y + offset,
        );
        for _ in 0..crate::testing::downs_to(&app, &crate::i18n::text(label), "readout menu") {
            crate::testing::press(&app, Key::DownArrow);
        }
        crate::testing::press(&app, Key::Return);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
    };
    choose("Show L only", true);
    let rows = app.get_rgb_readouts();
    assert!(rows.row_data(0).unwrap().luma_only);
    assert!(rows.row_data(1).unwrap().luma_only);
    let luma_size = card().size();
    assert!(luma_size.height < full_size.height / 2.0);
    assert!(luma_size.width <= full_size.width);
    app.invoke_readout_add(x, y + 50.0);
    assert!(app.get_rgb_readouts().row_data(2).unwrap().luma_only);
    app.invoke_readout_remove_all();
    app.invoke_readout_add(x, y);
    assert!(app.get_rgb_readouts().row_data(0).unwrap().luma_only);

    hover_open(&app, &state, 1);
    assert_eq!(app.get_rgb_readouts().row_count(), 0);
    state.borrow_mut().develop.shown_turn = Some((1, 0));
    app.invoke_readout_add(x, y);
    assert!(app.get_rgb_readouts().row_data(0).unwrap().luma_only);
    app.invoke_readout_add(x + 50.0, y);
    choose("Show RGB and L", false);
    assert!(!app.get_rgb_readouts().row_data(0).unwrap().luma_only);
    assert!(!app.get_rgb_readouts().row_data(1).unwrap().luma_only);
    assert_eq!(card().size(), full_size);
    app.invoke_readout_add(x - 50.0, y);
    assert!(!app.get_rgb_readouts().row_data(2).unwrap().luma_only);
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

#[test]
fn pinned_readouts_are_added_and_removed_from_context_menus() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton};

    let (app, _state, _worker) = hover_frame(1.0);
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 1,
            height: 1,
            pixels: vec![[42, 43, 44, 255]],
        })
    });
    let view = ElementHandle::find_by_element_id(&app, "App::view")
        .next()
        .unwrap();
    let origin = view.absolute_position();
    let (x, y) = view_middle(&app);
    crate::testing::click_with(&app, PointerEventButton::Right, origin.x + x, origin.y + y);
    let add = crate::i18n::text("Add RGB readout");
    for _ in 0..crate::testing::downs_to(&app, &add, "frame menu") {
        crate::testing::press(&app, Key::DownArrow);
    }
    crate::testing::press(&app, Key::Return);
    assert_eq!(app.get_rgb_readouts().row_count(), 1);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));

    let row = app.get_rgb_readouts().row_data(0).unwrap();
    crate::testing::click_with(
        &app,
        PointerEventButton::Right,
        origin.x + row.x + 12.0,
        origin.y + row.y + 12.0,
    );
    let remove = crate::i18n::text("Remove readout");
    for _ in 0..crate::testing::downs_to(&app, &remove, "readout menu") {
        crate::testing::press(&app, Key::DownArrow);
    }
    crate::testing::press(&app, Key::Return);
    assert_eq!(app.get_rgb_readouts().row_count(), 0);

    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
    app.invoke_readout_add(x - 30.0, y);
    app.invoke_readout_add(x + 30.0, y);
    let row = app.get_rgb_readouts().row_data(0).unwrap();
    crate::testing::click_with(
        &app,
        PointerEventButton::Right,
        origin.x + row.x + 12.0,
        origin.y + row.y + 12.0,
    );
    let remove_all = crate::i18n::text("Remove all readouts");
    for _ in 0..crate::testing::downs_to(&app, &remove_all, "readout menu") {
        crate::testing::press(&app, Key::DownArrow);
    }
    crate::testing::press(&app, Key::Return);
    assert_eq!(app.get_rgb_readouts().row_count(), 0);
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

/// A crop's handle over a pinned readout takes the press: its corner
/// over the pin's cross, its body over the card. The pin stays put.
#[test]
fn a_crop_handle_over_a_pinned_readout_takes_the_press() {
    use i_slint_backend_testing::ElementHandle;
    use std::cell::RefCell;

    let (app, _state, _worker) = hover_frame(1.0);
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 1,
            height: 1,
            pixels: vec![[42, 43, 44, 255]],
        })
    });
    let (x, y) = view_middle(&app);
    app.invoke_readout_add(x, y);
    let pin = app.get_rgb_readouts().row_data(0).unwrap();
    let origin = ElementHandle::find_by_element_id(&app, "App::view")
        .next()
        .unwrap()
        .absolute_position();
    app.set_crop_mode(true);
    app.set_crop_left(pin.x);
    app.set_crop_top(pin.y);
    app.set_crop_width(200.0);
    app.set_crop_height(200.0);
    let pressed = Rc::new(RefCell::new(Vec::new()));
    {
        let pressed = pressed.clone();
        app.on_crop_pressed(move |i| pressed.borrow_mut().push(i));
    }
    for (offset, id) in [(0.0, 0), (12.0, 8)] {
        pressed.borrow_mut().clear();
        click(&app, origin.x + pin.x + offset, origin.y + pin.y + offset);
        assert_eq!(*pressed.borrow(), [id], "the handle at {offset}");
    }
    let after = app.get_rgb_readouts().row_data(0).unwrap();
    assert_eq!((after.x, after.y), (pin.x, pin.y));
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

/// In the split view a pin reads the edit, so none shows, is put, or
/// is dragged left of the divider, on the Original: one the divider
/// moves past hides, and comes back when it moves back.
#[test]
fn pinned_readouts_stay_off_the_splits_original() {
    use i_slint_backend_testing::ElementHandle;

    let (app, _state, _worker) = hover_frame(1.0);
    HOVER_PICTURE.with(|p| {
        *p.borrow_mut() = Some(greycard_viewport::Rgba8 {
            width: 1,
            height: 1,
            pixels: vec![[42, 43, 44, 255]],
        })
    });
    app.set_beside_texture(slint::Image::from_rgba8(slint::SharedPixelBuffer::new(
        1, 1,
    )));
    app.set_beside_ready(true);
    app.set_beside_split(true);
    app.set_beside_on(true);
    app.set_beside_at(0.5);
    let (x, y) = view_middle(&app);
    app.invoke_readout_add(x / 2.0, y);
    assert_eq!(
        app.get_rgb_readouts().row_count(),
        0,
        "none on the Original"
    );
    app.invoke_readout_add(x * 1.5, y);
    assert_eq!(app.get_rgb_readouts().row_count(), 1, "one on the edit");
    app.invoke_readout_move(0, x / 2.0, y);
    let pin = app.get_rgb_readouts().row_data(0).unwrap();
    assert!(pin.x > x, "the drag stops at the divider: {}", pin.x);
    let cards = || ElementHandle::find_by_element_id(&app, "Viewport::readout-card").count();
    assert_eq!(cards(), 1);
    app.set_beside_at(0.9);
    assert_eq!(cards(), 0, "the divider past it hides it");
    app.set_beside_at(0.5);
    assert_eq!(cards(), 1, "and back shows it");
    HOVER_PICTURE.with(|p| p.borrow_mut().take());
}

/// The pointer leaving while the state is borrowed still takes the
/// color under it off the scope, a frame's time later.
#[test]
fn a_leave_while_the_state_is_borrowed_still_clears_the_readout() {
    let app = window(1);
    let (state, _worker) = crate::testing::retouch_state(&app);
    state.borrow_mut().develop.hover = Some((10.0, 10.0));
    app.set_scope_readout("R 1  G 2  B 3  L 2".into());
    {
        let _held = state.borrow_mut();
        app.invoke_view_hovered(false, 10.0, 10.0);
    }
    assert_eq!(app.get_scope_readout(), "R 1  G 2  B 3  L 2", "not yet");
    // Not tried again at once, so a borrow held across a nested
    // event loop does not spin it.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    assert_eq!(app.get_scope_readout(), "R 1  G 2  B 3  L 2", "not at once");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    assert_eq!(state.borrow().develop.hover, None);
    assert_eq!(app.get_scope_readout(), "");
}

#[test]
fn a_sheet_or_a_tool_asked_for_is_on_screen() {
    let app = crate::testing::window(1);
    let (_state, _worker) = crate::testing::retouch_state(&app);
    assert_eq!(Shown::sheet("export"), Ok(Shown::Export));
    assert_eq!(Shown::tool("guide"), Ok(Shown::Guide));
    assert_eq!(Shown::sheet("sync"), Ok(Shown::Sync));
    assert_eq!(Shown::sheet("synced"), Ok(Shown::Synced));
    assert_eq!(Shown::sheet("preset-onto-set"), Ok(Shown::PresetOntoSet));
    assert_eq!(Shown::sheet("preset-remove"), Ok(Shown::PresetRemove));
    assert_eq!(Shown::sheet("paste"), Ok(Shown::Paste));
    assert_eq!(Shown::sheet("pasted"), Ok(Shown::Pasted));
    assert!(Shown::sheet("guide").is_err());
    assert!(Shown::tool("export").is_err());
    assert_eq!(Shown::tool("effects"), Ok(Shown::Effects));
    Shown::Effects.open(&app);
    assert_eq!(app.get_panel_tab(), "Effects");
    app.set_panel_tab("Develop".into());

    Shown::Export.open(&app);
    assert!(app.get_export_open());
    Shown::Fetch.open(&app);
    assert!(app.get_fetch_open());
    assert!(!app.get_fetch_title().is_empty());
    app.set_fetch_open(false);
    assert_eq!(Shown::sheet("lenses"), Ok(Shown::Lenses));
    assert_eq!(Shown::sheet("settings"), Ok(Shown::Settings));
    Shown::Lenses.open(&app);
    assert!(app.get_fetch_open());
    assert!(
        app.get_fetch_text()
            .starts_with(&crate::panel::assets::lenses_why())
    );

    app.set_fetch_open(false);
    Shown::Settings.open(&app);
    assert!(app.get_settings_open());
    // No presets, nothing asked; else the longest name.
    Shown::PresetRemove.open(&app);
    assert_eq!(app.get_preset_confirm_remove(), -1);
    app.set_preset_names(slint::ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from("Muted Slide"),
        "Red-Filter Mono".into(),
        "Warm Negative".into(),
    ])));
    Shown::PresetRemove.open(&app);
    assert_eq!(app.get_preset_confirm_remove(), 1);
    app.set_preset_confirm_remove(-1);
    assert_eq!(Shown::sheet("preset-report"), Ok(Shown::PresetReport));
    assert_eq!(
        Shown::sheet("lightroom-written"),
        Ok(Shown::Lightroom(LightroomStep::Written))
    );
    assert_eq!(
        Shown::sheet("rawtherapee"),
        Ok(Shown::RawTherapee(RawTherapeeStep::Report))
    );
    assert_eq!(
        Shown::sheet("rawtherapee-offer"),
        Ok(Shown::RawTherapee(RawTherapeeStep::Offer))
    );
    assert_eq!(
        Shown::sheet("rawtherapee-written"),
        Ok(Shown::RawTherapee(RawTherapeeStep::Written))
    );
    // With no --lightroom catalog it opens nothing.
    Shown::Lightroom(LightroomStep::Roots).open(&app);
    assert!(!app.get_lr_open());
    Shown::PresetReport.open(&app);
    assert!(app.get_preset_report_open());
    assert_eq!(app.get_preset_report_title(), "Imported 2 of 3 presets");
    app.set_preset_report_open(false);

    // A tool brings the Crop tab with it.
    assert_eq!(app.get_panel_tab(), "Develop");
    Shown::Crop.open(&app);
    assert_eq!(app.get_panel_tab(), "Crop");
    assert!(app.get_crop_mode());
    Shown::Level.open(&app);
    assert!(app.get_level_mode());
    Shown::Guide.open(&app);
    assert_eq!(app.get_guide_mode(), "Vertical");
}

#[test]
fn tab_puts_the_panels_away_and_brings_them_back() {
    let app = crate::testing::window(3);
    let (_state, _worker) = crate::testing::retouch_state(&app);
    let tab = slint::platform::Key::Tab;
    let hidden = |app: &App| {
        (
            app.get_left_hidden(),
            app.get_right_hidden(),
            app.get_strip_hidden(),
        )
    };
    assert_eq!(hidden(&app), (false, false, false));
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (true, true, true), "Tab hides them");
    crate::testing::press(&app, tab);
    assert_eq!(
        hidden(&app),
        (false, false, false),
        "and Tab again shows them"
    );

    // One put away on its own: Tab puts the rest away with it,
    // and brings back only those it put away.
    use slint::platform::Key;
    for (key, alone) in [
        (Key::F7, (true, false, false)),
        (Key::F8, (false, true, false)),
        (Key::F6, (false, false, true)),
    ] {
        crate::testing::press(&app, key);
        assert_eq!(hidden(&app), alone, "{key:?} alone");
        crate::testing::press(&app, tab);
        assert_eq!(hidden(&app), (true, true, true));
        crate::testing::press(&app, tab);
        assert_eq!(hidden(&app), alone, "{key:?}'s pane stays away");
        crate::testing::press(&app, key);
    }
    assert_eq!(hidden(&app), (false, false, false));

    // The tester's: the strip put away by its button, Tab twice.
    app.set_strip_hidden(true);
    crate::testing::press(&app, tab);
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, false, true), "the strip stays away");
    app.set_strip_hidden(false);

    // All three put away by hand: the bars still show, so Tab puts
    // them away too, and Tab again brings back the bars alone.
    for key in [Key::F6, Key::F7, Key::F8] {
        crate::testing::press(&app, key);
    }
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (true, true, true));
    assert!(app.get_top_hidden(), "the bars go too");
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (true, true, true), "the hand stands");
    assert!(!app.get_top_hidden(), "the bars back");
    for key in [Key::F6, Key::F7, Key::F8] {
        crate::testing::press(&app, key);
    }
    assert_eq!(hidden(&app), (false, false, false));

    // Put away by Tab, then by hand the right panel shown and put
    // away again: Tab leaves it away and brings back the rest.
    crate::testing::press(&app, tab);
    crate::testing::press(&app, Key::F8);
    crate::testing::press(&app, Key::F8);
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, true, false), "the hand since");
    crate::testing::press(&app, Key::F8);

    // Put away by Tab, one shown by hand: Tab puts it away with
    // the rest, and brings back all three.
    crate::testing::press(&app, tab);
    crate::testing::press(&app, Key::F8);
    assert_eq!(hidden(&app), (true, false, true));
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (true, true, true));
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, false, false), "all Tab put away");

    // A glance at the strip between two Tabs: all three back.
    crate::testing::press(&app, tab);
    crate::testing::press(&app, Key::F6);
    crate::testing::press(&app, tab);
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, false, false), "a glance at the strip");

    // Tab in the loupe, then Library (which keeps its own sidebars and
    // Tab state, and the grid its own strip): its Tab puts the left
    // pane and the grid's strip away, and back in Develop its panes are
    // as Tab left them, so the next Tab brings all three back.
    crate::testing::press(&app, tab);
    app.set_grid_open(true);
    crate::testing::settle(&app);
    assert_eq!(hidden(&app), (false, true, false), "Library's own");
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (true, true, true), "Library's Tab");
    app.set_grid_open(false);
    crate::testing::settle(&app);
    assert_eq!(hidden(&app), (true, true, true));
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, false, false), "Develop's Tab");

    // The bottom strip handle and StripBar's hide button, a hand like F6:
    // shown and put away again while Tab has all three away, it stays away.
    crate::testing::press(&app, tab);
    crate::testing::click_id(&app, "App::bottom-strip");
    assert_eq!(hidden(&app), (true, true, false), "the handle shows it");
    crate::testing::click_id(&app, "StripBar::strip-collapse");
    assert_eq!(hidden(&app), (true, true, true));
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, false, true), "the handle's hand kept");
    crate::testing::press(&app, Key::F6);

    // The loupe's Tab memory holds across a visit to Library, whatever
    // Library's own Tab does there.
    crate::testing::press(&app, Key::F6);
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (true, true, true));
    app.set_grid_open(true);
    crate::testing::settle(&app);
    crate::testing::press(&app, tab);
    crate::testing::press(&app, tab);
    app.set_grid_open(false);
    crate::testing::settle(&app);
    assert_eq!(hidden(&app), (true, true, true));
    crate::testing::press(&app, tab);
    assert_eq!(hidden(&app), (false, false, true), "kept across Library");
    crate::testing::press(&app, Key::F6);
    assert_eq!(hidden(&app), (false, false, false));

    // A sheet has the keys: Tab under it is not this one.
    app.set_export_open(true);
    crate::testing::press(&app, tab);
    crate::testing::press(&app, Key::F8);
    assert_eq!(hidden(&app), (false, false, false), "not under a sheet");
    app.set_export_open(false);

    // In Library's grid the strip stays under the sheet, and F6 and
    // Tab reach it there as in the Loupe. The grid's own strip is as
    // Library's Tab left it above: away.
    app.set_grid_open(true);
    crate::testing::settle(&app);
    let before = hidden(&app);
    assert!(before.2, "the grid's strip, as its Tab left it");
    crate::testing::press(&app, Key::F6);
    assert_eq!(hidden(&app), (before.0, before.1, false), "F6 in the grid");
    crate::testing::press(&app, Key::F6);
    assert_eq!(hidden(&app), before);
}

#[test]
fn each_panel_puts_away_on_its_own() {
    let app = crate::testing::window(3);
    let (_state, _worker) = crate::testing::retouch_state(&app);
    use slint::platform::Key;
    crate::testing::press(&app, Key::F8);
    assert!(app.get_right_hidden(), "F8 the develop panel");
    assert!(!app.get_left_hidden() && !app.get_strip_hidden());
    crate::testing::press(&app, Key::F6);
    assert!(app.get_strip_hidden(), "F6 the strip");
    assert!(!app.get_left_hidden());
    crate::testing::press(&app, Key::F8);
    crate::testing::press(&app, Key::F6);
    assert!(
        !app.get_right_hidden() && !app.get_strip_hidden(),
        "and back"
    );

    // What the settings keep is what the window shows.
    crate::testing::press(&app, Key::F7);
    let kept = crate::panel::startup::remember(&app);
    assert!(kept.hide_left && !kept.hide_right && !kept.hide_strip);
}

/// The viewport frames the open frame's develop by the camera's
/// frame as the export does (`stages::Facts::camera`), at each turn
/// of the frame and while a turn pressed since lags the develop;
/// a raw whose camera framed nothing, and a merge, are not framed.
#[test]
fn the_viewport_frames_by_the_cameras_frame_as_the_export() {
    use greycard_core::raw::{CameraFrame, Orientation, Rect};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let area = Rect {
        x: 8,
        y: 8,
        width: 2,
        height: 2,
    };
    let mut frame = daylight_frame();
    frame.crop = Some(area);
    frame.orientation = Orientation::Rotate90;
    frame.shot.camera_frame = Some(CameraFrame {
        area,
        frame: Rect {
            x: 8,
            y: 8,
            width: 2,
            height: 1,
        },
        orientation: Orientation::Rotate90,
    });
    for (developed, now) in [(0u8, 0u8), (1, 1), (2, 2), (3, 3), (0, 1), (1, 3)] {
        let mut st = state.borrow_mut();
        st.sidecars[0].turn = now;
        st.develop.shown_turn = Some((0, developed));
        st.develop.drawn_camera = camera_of_frame(&frame);
        let viewport = camera_crop(&st);
        let export = greycard_engine::stages::Facts::raw(&frame, now).camera();
        assert_eq!(viewport, export, "developed at {developed}, now at {now}");
        assert!(viewport.is_some());
    }
    let mut whole = frame.clone();
    whole.shot.camera_frame = None;
    assert_eq!(camera_of_frame(&whole), None);
    let mut merged = frame.clone();
    merged.dng.merged = Some(Default::default());
    assert_eq!(camera_of_frame(&merged), None, "a merge opens whole");
}

/// The zoom keys' 1:1 and 3:1 from fit go to where the camera
/// focused, turned with the frame, and back to fit; from any other
/// zoom, with no focus point, one the crop leaves out, or another
/// frame's develop drawn, they zoom about the view's center as ever.
#[test]
fn the_zoom_key_goes_to_the_cameras_focus_point() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = hover_frame(1.0);
    let zoom = || state.borrow().develop.zoom;
    let center = || state.borrow().develop.center;
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5;
    // Right of and above the middle of the unturned 6000 by 4000.
    let point = FocusPoint {
        area: [0.7, 0.2, 0.1, 0.1],
        aspect: 1.5,
    };
    let fit = || {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.center = (3000.0, 2000.0);
    };
    state.borrow_mut().develop.drawn_focus = Some((point, Orientation::Normal));
    app.invoke_zoom_key(1.0);
    assert_eq!(zoom(), 1.0);
    assert!(near(center(), (4500.0, 1000.0)), "{:?}", center());
    app.invoke_zoom_key(1.0);
    assert_eq!(zoom(), 0.0, "and back to fit");
    assert!(near(center(), (3000.0, 2000.0)));

    // 3:1 goes there from fit too, and back to fit.
    app.invoke_zoom_key(3.0);
    assert_eq!(zoom(), 3.0);
    assert!(near(center(), (4500.0, 1000.0)), "{:?}", center());
    app.invoke_zoom_key(3.0);
    assert_eq!(zoom(), 0.0);
    fit();

    // From any zoom but fit, either key zooms about the view's
    // center as it always did, keeping the place: from 3:1 panned
    // onto a detail, 1:1 there; from a scroll's 150%, 3:1 there.
    for (from, key) in [(3.0, 1.0), (1.5, 3.0), (1.5, 1.0)] {
        {
            let mut st = state.borrow_mut();
            st.develop.zoom = from;
            st.develop.center = (1200.0, 3100.0);
        }
        app.invoke_zoom_key(key);
        assert_eq!(zoom(), key, "from {from}");
        assert!(
            near(center(), (1200.0, 3100.0)),
            "from {from}: {:?}",
            center()
        );
        fit();
    }

    // A raw turned a quarter by its tag develops 4000 by 6000: the
    // point at the top right of the sensor is at the bottom right.
    {
        let mut st = state.borrow_mut();
        st.develop.drawn_focus = Some((point, Orientation::Rotate90));
        st.develop.source_size = (4000, 6000);
        st.develop.image_size = (4000, 6000);
        st.develop.center = (2000.0, 3000.0);
    }
    app.invoke_zoom_key(1.0);
    assert!(near(center(), (3000.0, 4500.0)), "{:?}", center());
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.center = (2000.0, 3000.0);
    }

    // A crop of the bottom right quarter keeps it, nearer the
    // crop's corner.
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(0.5);
    app.set_geo_crop_y(0.5);
    app.set_geo_crop_w(0.5);
    app.set_geo_crop_h(0.5);
    app.invoke_zoom_key(1.0);
    assert!(near(center(), (1000.0, 1500.0)), "{:?}", center());
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.center = (1000.0, 1500.0);
    }

    // One of the top left leaves it out: the view's center.
    app.set_geo_crop_x(0.0);
    app.set_geo_crop_y(0.0);
    app.invoke_zoom_key(1.0);
    assert_eq!(zoom(), 1.0);
    assert!(near(center(), (1000.0, 1500.0)), "{:?}", center());
}

/// With no focus point, or another frame's develop on screen, the
/// zoom key's 1:1 is about the view's center.
#[test]
fn the_zoom_key_without_a_focus_point_zooms_about_the_middle() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = hover_frame(1.0);
    let center = || state.borrow().develop.center;
    app.invoke_zoom_key(1.0);
    assert_eq!(state.borrow().develop.zoom, 1.0);
    assert_eq!(center(), (3000.0, 2000.0));
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.drawn_focus = Some((
            FocusPoint {
                area: [0.0, 0.0, 0.1, 0.1],
                aspect: 1.5,
            },
            Orientation::Normal,
        ));
        // The picture drawn is another frame's.
        st.develop.shown_turn = Some((5, 0));
    }
    app.invoke_zoom_key(1.0);
    assert_eq!(center(), (3000.0, 2000.0));
}

/// A key pressed before the frame's develop has landed zooms about
/// the middle; its develop landing with a point then takes the view
/// there, at 1:1 and at 3:1, but not once the view was panned or
/// zoomed, nor on another frame.
#[test]
fn a_focus_point_that_comes_late_takes_an_untouched_key_zoom_there() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = hover_frame(1.0);
    let center = || state.borrow().develop.center;
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5;
    let point = Some((
        FocusPoint {
            area: [0.7, 0.2, 0.1, 0.1],
            aspect: 1.5,
        },
        Orientation::Normal,
    ));
    // The frame's own develop lands, with its point.
    let arrive = || {
        let mut st = state.borrow_mut();
        st.develop.shown_turn = Some((0, current_turn(&st)));
        st.develop.drawn_focus = point;
        focus_arrived(&mut st, &app);
    };
    // At fit, another frame's develop still drawn.
    let reset = || {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.center = (3000.0, 2000.0);
        st.develop.drawn_focus = None;
        st.develop.shown_turn = Some((5, 0));
    };
    for level in [1.0, 3.0] {
        reset();
        app.invoke_zoom_key(level);
        assert!(near(center(), (3000.0, 2000.0)));
        assert!(state.borrow().develop.focus_pending.is_some(), "waits");
        arrive();
        assert_eq!(state.borrow().develop.zoom, level);
        assert!(near(center(), (4500.0, 1000.0)), "{level}: {:?}", center());

        // Panned since: left where it is.
        reset();
        app.invoke_zoom_key(level);
        state.borrow_mut().develop.center = (2900.0, 2000.0);
        arrive();
        assert!(near(center(), (2900.0, 2000.0)), "{:?}", center());

        // Zoomed since: left.
        reset();
        app.invoke_zoom_key(level);
        state.borrow_mut().develop.zoom = level * 1.25;
        arrive();
        assert!(near(center(), (3000.0, 2000.0)));

        // Another frame since: left.
        reset();
        app.invoke_zoom_key(level);
        if let Some(pending) = state.borrow_mut().develop.focus_pending.as_mut() {
            pending.frame.path = "elsewhere.cr3".into();
        }
        arrive();
        assert!(near(center(), (3000.0, 2000.0)));
        assert!(state.borrow().develop.focus_pending.is_none());
    }
}

/// A develop that lands with no point the view can take (one the
/// edit's crop leaves out) is the answer to the press: the wait is
/// dropped, and a later re-center by a change of the crop or a turn
/// does not take the view anywhere. A develop already landed with
/// no point, and a compare view, never wait at all.
#[test]
fn a_develop_that_answers_with_no_point_drops_the_wait() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = hover_frame(1.0);
    let pending = || state.borrow().develop.focus_pending.clone();
    let point = Some((
        FocusPoint {
            area: [0.7, 0.2, 0.1, 0.1],
            aspect: 1.5,
        },
        Orientation::Normal,
    ));
    {
        let mut st = state.borrow_mut();
        st.develop.shown_turn = Some((5, 0));
    }
    // A crop of the bottom left quarter leaves the point out.
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(0.0);
    app.set_geo_crop_y(0.5);
    app.set_geo_crop_w(0.5);
    app.set_geo_crop_h(0.5);
    app.invoke_zoom_key(1.0);
    assert!(pending().is_some());
    {
        let mut st = state.borrow_mut();
        st.develop.shown_turn = Some((0, current_turn(&st)));
        st.develop.drawn_focus = point;
        focus_arrived(&mut st, &app);
    }
    assert!(pending().is_none(), "answered: none it can take");
    // The crop taken off, the view re-centered as a draw does: no
    // jump minutes after the press.
    app.set_geo_has_crop(false);
    {
        let mut st = state.borrow_mut();
        st.develop.center = (3000.0, 2000.0);
        focus_arrived(&mut st, &app);
        assert_eq!(st.develop.center, (3000.0, 2000.0));
    }

    // The frame's develop on screen with no point: no wait.
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.drawn_focus = None;
    }
    app.invoke_zoom_key(1.0);
    assert!(pending().is_none());
}

/// A raw of a camera that is Rec.2020 itself, calibrated under
/// D65, its as-shot gains a daylight's: enough of a frame for the
/// white balance to resolve against.
pub(crate) fn daylight_frame() -> RawFrame {
    use greycard_core::raw::{Calibration, CfaPattern, LevelPattern, Levels, Samples};
    let m = greycard_core::color::WORKING_SPACE
        .from_xyz_matrix()
        .expect("Rec.2020 inverts");
    RawFrame {
        make: "Test".into(),
        model: "Cam".into(),
        other_names: Vec::new(),
        width: 2,
        height: 2,
        channels: 1,
        layout: greycard_core::raw::SensorLayout::Cfa(CfaPattern::rggb()),
        samples: Samples::U16(vec![500; 4]),
        levels: Levels {
            black: LevelPattern::uniform(0.0, 1),
            white: LevelPattern::uniform(1000.0, 1),
            black_deltas: None,
            saturation: None,
        },
        as_shot_coefficients: Some([1.0, 1.0, 1.0]),
        calibrations: vec![Calibration {
            illuminant: 21,
            color_matrix: m.rows.iter().flatten().map(|&v| v as f32).collect(),
            forward_matrix: None,
        }],
        crop: None,
        orientation: Orientation::Normal,
        shot: Default::default(),
        dng: Default::default(),
    }
}

/// The Temperature and Tint sliders are live under As shot, showing
/// the camera's white; a drag of Temperature turns As shot off by
/// itself, leaves the slider where the pointer let go, and is one
/// step of the history; As shot switched back on puts the sliders
/// and the picture back. Judged on the picture developed: a white
/// patch, neutral as shot, warms with the move and is neutral again
/// after.
#[test]
fn moving_temperature_turns_as_shot_off_and_as_shot_puts_it_back() {
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    // A white patch, 32 by 32, under daylight.
    let frame = RawFrame {
        width: 32,
        height: 32,
        samples: greycard_core::raw::Samples::U16(vec![500; 32 * 32]),
        ..daylight_frame()
    };
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    let as_shot = (shot.temp_tint.cct as f32, shot.temp_tint.duv as f32);
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
        st.develop.frame = Some((Arc::new(frame.clone()), Box::new(profile)));
        st.develop.shown_turn = Some((0, current_turn(&st)));
        // As the decode's landing leaves the panel.
        st.develop.as_shot_white = Some(as_shot);
    }
    app.set_raw_input(true);
    app.set_temperature(as_shot.0);
    app.set_tint(as_shot.1);
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    assert!(app.get_as_shot());
    let steps = state.borrow().sidecars[0].history.len();
    // The white patch's middle as the edit on the panel develops it.
    let patch = |app: &App| {
        let edit = read_edit(app, &state.borrow().develop.edit, None);
        let developed = greycard_core::develop::develop(
            &frame,
            &edit.settings(&greycard_edit_io::Stores::user()),
        )
        .expect("the patch develops");
        developed.image.pixel(16, 16)
    };
    let neutral = patch(&app);
    assert!(
        (neutral[0] / neutral[2] - 1.0).abs() < 0.02,
        "as shot, the white is white: {neutral:?}"
    );

    // A drag of the Temperature handle, a third of the track to
    // the right: live under As shot, and the move turns it off.
    let (at, size) = crate::testing::by_id(&app, "WhiteBalanceSection::temperature-slider");
    let (left, right) = (at.x + 68.0, at.x + size.width - 60.0);
    let fraction = (as_shot.0 - 2000.0) / 10000.0;
    let x = left + fraction * (right - left);
    let y = at.y + size.height / 2.0;
    crate::testing::drag(&app, &[(x, y), (x + 10.0, y), (x + 60.0, y)]);
    wait();
    assert!(!app.get_as_shot(), "the move turned As shot off");
    let moved = app.get_temperature();
    assert!(moved > as_shot.0 + 2000.0, "{moved} from {}", as_shot.0);
    assert_eq!(app.get_tint(), as_shot.1, "the tint stays the camera's");
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::Custom {
            temperature: moved as f64,
            tint: as_shot.1 as f64,
        }
    );
    assert_eq!(
        state.borrow().sidecars[0].history.len(),
        steps + 1,
        "the move is one step"
    );
    let warmed = patch(&app);
    assert!(
        warmed[0] / warmed[2] > neutral[0] / neutral[2] * 1.1,
        "a higher temperature renders warmer: {warmed:?} against {neutral:?}"
    );

    // As shot back on: the camera's white on the sliders and on
    // the picture.
    crate::testing::click_switch_by_id(&app, "WhiteBalanceSection::as-shot-toggle");
    wait();
    assert!(app.get_as_shot());
    assert_eq!((app.get_temperature(), app.get_tint()), as_shot);
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::AsShot
    );
    assert_eq!(patch(&app), neutral);
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 2);

    // A custom pair, from a drag of each slider.
    let drag_slider = |id: &str, value: f32, low: f32, high: f32, by: f32| {
        let (at, size) = crate::testing::by_id(&app, id);
        let (left, right) = (at.x + 68.0, at.x + size.width - 60.0);
        let x = left + (value - low) / (high - low) * (right - left);
        let y = at.y + size.height / 2.0;
        crate::testing::drag(&app, &[(x, y), (x + by / 6.0, y), (x + by, y)]);
        wait();
    };
    drag_slider(
        "WhiteBalanceSection::temperature-slider",
        as_shot.0,
        2000.0,
        12000.0,
        60.0,
    );
    drag_slider(
        "WhiteBalanceSection::tint-slider",
        as_shot.1,
        -0.05,
        0.05,
        -40.0,
    );
    let custom = (app.get_temperature(), app.get_tint());
    assert!(!app.get_as_shot());
    assert!(custom.0 > as_shot.0 && custom.1 < as_shot.1, "{custom:?}");
    let steps = state.borrow().sidecars[0].history.len();
    // A double-click on a slider puts it alone back to the camera's
    // value, and nothing else: As shot stays off. One step each.
    let double_click = |id: &str| {
        // Clear of the last click, so the two here are a pair.
        slint::platform::update_timers_and_animations();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(600));
        slint::platform::update_timers_and_animations();
        let (at, size) = crate::testing::by_id(&app, id);
        let (x, y) = (at.x + 30.0, at.y + size.height / 2.0);
        crate::testing::click(&app, x, y);
        crate::testing::click(&app, x, y);
        wait();
    };
    double_click("WhiteBalanceSection::temperature-slider");
    assert_eq!(
        (app.get_temperature(), app.get_tint()),
        (as_shot.0, custom.1)
    );
    assert!(!app.get_as_shot());
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    double_click("WhiteBalanceSection::tint-slider");
    assert_eq!((app.get_temperature(), app.get_tint()), as_shot);
    assert!(!app.get_as_shot(), "both at the camera's, and still custom");
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::Custom {
            temperature: as_shot.0 as f64,
            tint: as_shot.1 as f64,
        }
    );
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 2);

    // As shot switched on from a custom pair: both sliders, and the
    // picture, at the camera's.
    drag_slider(
        "WhiteBalanceSection::temperature-slider",
        as_shot.0,
        2000.0,
        12000.0,
        -60.0,
    );
    drag_slider(
        "WhiteBalanceSection::tint-slider",
        as_shot.1,
        -0.05,
        0.05,
        40.0,
    );
    assert!(!app.get_as_shot());
    assert_ne!(patch(&app), neutral);
    crate::testing::click_switch_by_id(&app, "WhiteBalanceSection::as-shot-toggle");
    wait();
    assert!(app.get_as_shot());
    assert_eq!((app.get_temperature(), app.get_tint()), as_shot);
    assert_eq!(patch(&app), neutral);
}

/// The Auto button reads the whole picture and sets the white it
/// finds the way the Neutral dropper does: As shot off, the
/// temperature and tint moved, one step of the history. A picture
/// that is all grey under a warm light, developed at daylight,
/// wants a lower temperature than the daylight it was shot at.
#[test]
fn auto_white_balance_sets_the_white_in_one_step() {
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let frame = daylight_frame();
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
        st.develop.frame = Some((Arc::new(frame), Box::new(profile)));
    }
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    app.set_as_shot(true);
    let (temperature, tint) = (app.get_temperature(), app.get_tint());
    let steps = state.borrow().sidecars[0].history.len();

    // The picture on the GPU is not this frame's develop yet (a
    // frame was chosen and its develop has not landed): neither
    // Auto nor the Neutral dropper reads it.
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((vec![[0.3; 3]; 1000], 40)));
    app.invoke_wb_auto();
    assert_eq!(app.get_status(), "auto white balance: wait for the develop");
    assert_eq!(
        white_from_neutral(state.borrow_mut(), &app, [0.3, 0.3, 0.2]),
        Err(NeutralMiss::Waiting)
    );
    assert_eq!(
        NeutralMiss::Waiting.said(false),
        "white balance: wait for the develop"
    );
    assert!(app.get_as_shot());
    AUTO_WHITE_GRID.with(|g| g.borrow_mut().take());
    {
        let mut st = state.borrow_mut();
        st.develop.shown_turn = Some((0, current_turn(&st)));
    }
    // A neutral that names no white says so, in each one's words.
    assert_eq!(
        white_from_neutral(state.borrow_mut(), &app, [0.0, 0.3, 0.3]),
        Err(NeutralMiss::NoWhite)
    );
    assert_eq!(NeutralMiss::NoWhite.said(false), "nothing to read there");
    assert_eq!(
        NeutralMiss::NoWhite.said(true),
        "auto white balance: nothing neutral to read"
    );
    assert!(app.get_as_shot());

    // Too little to read: nothing moves, and the status says why.
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((vec![[0.99; 3]; 1000], 40)));
    app.invoke_wb_auto();
    assert_eq!(app.get_status(), auto_white_too_little());
    assert!(app.get_as_shot());

    let grid: Vec<[f32; 3]> = (0..2000)
        .map(|i| {
            let level = 0.05 + 0.5 * i as f32 / 2000.0;
            [1.25 * level, level, 0.7 * level]
        })
        .collect();
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid, 40)));
    app.invoke_wb_auto();
    wait();
    assert!(!app.get_as_shot());
    assert_ne!(app.get_tint(), tint);
    assert_ne!(app.get_temperature(), temperature);
    assert!(
        (app.get_temperature() as f64) < shot.temp_tint.cct - 500.0,
        "{} against {}",
        app.get_temperature(),
        shot.temp_tint.cct
    );
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
}

/// A daylight raw open at As shot, its develop landed: the camera's
/// white as the sliders show it.
fn a_raw_up(app: &App, state: &Rc<Shared>) -> (f32, f32) {
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    let frame = daylight_frame();
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    let camera = (shot.temp_tint.cct as f32, shot.temp_tint.duv as f32);
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
        st.develop.frame = Some((Arc::new(frame), Box::new(profile)));
        st.develop.shown_turn = Some((0, current_turn(&st)));
        st.develop.as_shot_white = Some(camera);
    }
    app.set_raw_input(true);
    app.set_as_shot(true);
    app.set_temperature(camera.0);
    app.set_tint(camera.1);
    camera
}

fn settle() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
}

/// As shot's switch flipped, as a click does it.
fn switch_as_shot(app: &App, on: bool) {
    app.set_as_shot(on);
    app.invoke_as_shot_toggled();
    settle();
}

/// A slider moved, as the section's `changed` does it.
fn move_white(app: &App, temperature: f32, tint: f32) {
    app.set_as_shot(false);
    app.set_temperature(temperature);
    app.set_tint(tint);
    app.invoke_develop_changed();
    settle();
}

fn sliders(app: &App) -> (bool, f32, f32) {
    (app.get_as_shot(), app.get_temperature(), app.get_tint())
}

/// Discussion 59: As shot switched off gives back the custom white
/// its switch replaced, one step each way; with none replaced (the
/// frame opened at As shot) the sliders stay at the camera's.
#[test]
fn as_shot_off_gives_back_the_white_it_replaced() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let camera = a_raw_up(&app, &state);
    settle();
    let steps = || state.borrow().sidecars[0].history.len();
    let wb = || state.borrow().develop.edit.white_balance.clone();
    let custom = |t: f32, d: f32| WhiteBalance::Custom {
        temperature: t as f64,
        tint: d as f64,
    };

    // Opened at As shot: nothing to give back.
    let at = steps();
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), (false, camera.0, camera.1));
    assert_eq!(wb(), custom(camera.0, camera.1));
    assert_eq!(steps(), at + 1);

    // A custom white, As shot on and off: the custom white again.
    move_white(&app, 4000.0, 0.01);
    let at = steps();
    switch_as_shot(&app, true);
    assert_eq!(sliders(&app), (true, camera.0, camera.1));
    assert_eq!(wb(), WhiteBalance::AsShot);
    assert_eq!(steps(), at + 1, "on is one step");
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), (false, 4000.0, 0.01));
    assert_eq!(wb(), custom(4000.0, 0.01));
    assert_eq!(steps(), at + 2, "off is one step");
    assert!(state.borrow().develop.before_as_shot.is_none());
    // Given back once: on and off again remembers it anew.
    switch_as_shot(&app, true);
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), (false, 4000.0, 0.01));
}

/// Undo and redo across As shot's switch end on states that
/// existed: the undo of "on" shows the custom white and forgets it,
/// so the redo's As shot gives back nothing; the undo of the "off"
/// that gave it back shows As shot, and an undo past that the
/// custom white.
#[test]
fn as_shot_s_memory_and_the_history_agree() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let camera = a_raw_up(&app, &state);
    settle();
    move_white(&app, 4000.0, 0.01);
    let custom = (false, 4000.0, 0.01);
    let shot = (true, camera.0, camera.1);

    // On, off (given back), undo, undo, redo, redo.
    switch_as_shot(&app, true);
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), custom);
    app.invoke_undo();
    assert_eq!(sliders(&app), shot);
    app.invoke_undo();
    assert_eq!(sliders(&app), custom);
    app.invoke_redo();
    assert_eq!(sliders(&app), shot);
    app.invoke_redo();
    assert_eq!(sliders(&app), custom);

    // On, undo: the custom white, nothing remembered; redo: As
    // shot, and off then leaves the camera's.
    switch_as_shot(&app, true);
    app.invoke_undo();
    assert_eq!(sliders(&app), custom);
    assert!(state.borrow().develop.before_as_shot.is_none());
    app.invoke_redo();
    assert_eq!(sliders(&app), shot);
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), (false, camera.0, camera.1));

    // Undo that off, then on again from a custom white undone to:
    // remembered once, given back once.
    app.invoke_undo();
    app.invoke_undo();
    assert_eq!(sliders(&app), custom);
    switch_as_shot(&app, true);
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), custom);
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::Custom {
            temperature: 4000.0,
            tint: 0.01_f32 as f64,
        }
    );
}

/// Issue 128: each preset sets both sliders to its light and As
/// shot off, one step; an undo goes back to the white before it.
#[test]
fn a_white_balance_preset_sets_the_sliders_in_one_step() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let camera = a_raw_up(&app, &state);
    settle();
    let steps = || state.borrow().sidecars[0].history.len();
    let mut before = (true, camera.0, camera.1);
    for (key, temperature, tint) in crate::panel::color::WHITE_PRESETS {
        let at = steps();
        app.invoke_wb_preset(key.into());
        settle();
        assert_eq!(sliders(&app), (false, temperature, tint), "{key}");
        assert_eq!(
            state.borrow().develop.edit.white_balance,
            WhiteBalance::Custom {
                temperature: temperature as f64,
                tint: tint as f64,
            },
            "{key}"
        );
        assert_eq!(steps(), at + 1, "{key} is one step");
        app.invoke_undo();
        assert_eq!(sliders(&app), before, "{key} undone");
        app.invoke_redo();
        assert_eq!(sliders(&app), (false, temperature, tint), "{key} redone");
        before = sliders(&app);
    }
    // The six, in the menu's order.
    let keys: Vec<_> = crate::panel::color::WHITE_PRESETS
        .iter()
        .map(|p| p.0)
        .collect();
    assert_eq!(
        keys,
        [
            "Daylight",
            "Cloudy",
            "Shade",
            "Tungsten",
            "Fluorescent",
            "Flash"
        ]
    );
    // A key that is no preset changes nothing.
    let at = steps();
    app.invoke_wb_preset("Candle".into());
    settle();
    assert_eq!(sliders(&app), before);
    assert_eq!(steps(), at);
}

/// Where the camera's file carries its own presets, a pick sets the
/// light whose gains are the camera's, one step; a preset it does not
/// carry, and one whose gains will not resolve, is the fixed light. An
/// edit already at a fixed light keeps its numbers.
#[test]
fn a_preset_is_the_cameras_own_where_its_file_carries_one() {
    use greycard_core::color::{WhitePoint, resolve_white_balance};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    a_raw_up(&app, &state);
    app.invoke_wb_preset("Shade".into());
    settle();
    let fixed = sliders(&app);
    assert_eq!(fixed, (false, 7500.0, 0.003));

    let tungsten = [0.7, 1.0, 1.6];
    let shade = [1.15, 1.0, 0.85];
    {
        let mut st = state.borrow_mut();
        let (frame, _) = st.develop.frame.as_mut().unwrap();
        Arc::get_mut(frame).unwrap().shot.camera_whites = greycard_core::raw::CameraWhites {
            shade: Some(shade),
            tungsten: Some(tungsten),
            fluorescent: Some([f64::NAN, 1.0, 1.0]),
            ..Default::default()
        };
    }
    assert_eq!(sliders(&app), fixed, "the edit at a fixed light stands");
    for (key, gains) in [("Tungsten", tungsten), ("Shade", shade)] {
        let steps = || state.borrow().sidecars[0].history.len();
        let at = steps();
        app.invoke_wb_preset(key.into());
        settle();
        assert_eq!(steps(), at + 1, "{key} is one step");
        let mut st = state.borrow_mut();
        let WhiteBalance::Custom { temperature, tint } = st.develop.edit.white_balance else {
            panic!("{key}: {:?}", st.develop.edit.white_balance);
        };
        let profile = crate::panel::color::white_profile(&mut st).unwrap();
        let (frame, _) = st.develop.frame.as_ref().unwrap();
        let light = greycard_core::TempTint {
            cct: temperature,
            duv: tint,
        };
        let white = resolve_white_balance(frame, &profile, WhitePoint::TempTint(light)).unwrap();
        let got = [
            white.coefficients.x(),
            white.coefficients.y(),
            white.coefficients.z(),
        ];
        for c in 0..3 {
            let (got, own) = (got[c] / got[1], gains[c]);
            assert!((got / own - 1.0).abs() < 0.002, "{key}: {got} for {own}");
        }
        // Picked again, it is the same light and no step.
        drop(st);
        let at = (steps(), sliders(&app));
        app.invoke_wb_preset(key.into());
        settle();
        assert_eq!((steps(), sliders(&app)), at, "{key} twice");
    }
    for (key, temperature, tint) in [
        ("Cloudy", 6500.0, 0.003),
        ("Fluorescent", 3800.0, 0.007),
        ("Flash", 5500.0, 0.0),
    ] {
        app.invoke_wb_preset(key.into());
        settle();
        assert_eq!(sliders(&app), (false, temperature, tint), "{key}");
    }
}

/// Before the open frame's decode lands, the frame in hand is the last
/// one's: a preset on a Canon raw waits and says so, and one on a raw
/// that carries none is set at once, never by the last frame's.
#[test]
fn a_preset_waits_for_a_decode_that_may_carry_the_cameras() {
    let app = window(2);
    let mut files = crate::testing::folder(2);
    files[1].set_extension("ARW");
    let (state, _worker) = crate::testing::state_for(&app, files);
    a_raw_up(&app, &state);
    {
        let mut st = state.borrow_mut();
        let (frame, _) = st.develop.frame.as_mut().unwrap();
        Arc::get_mut(frame).unwrap().shot.camera_whites.tungsten = Some([0.7, 1.0, 1.6]);
        st.develop.as_shot_white = None;
    }
    settle();
    let before = sliders(&app);
    app.set_status("".into());
    app.invoke_wb_preset("Tungsten".into());
    settle();
    assert_eq!(sliders(&app), before);
    assert!(!app.get_status().is_empty(), "it says it waits");

    app.invoke_select(1);
    state.borrow_mut().develop.as_shot_white = None;
    app.invoke_wb_preset("Tungsten".into());
    settle();
    assert_eq!(sliders(&app), (false, 2850.0, 0.0));
}

/// Auto's chevron opens the presets on a raw, and a pick from the
/// keys sets the white as a call does. A picture has no menu.
#[test]
fn autos_menu_holds_the_presets_on_a_raw_alone() {
    use slint::platform::Key;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    a_raw_up(&app, &state);
    settle();
    let names = [
        "Daylight",
        "Cloudy",
        "Shade",
        "Tungsten",
        "Fluorescent",
        "Flash",
    ];
    let shown = |app: &App| {
        names
            .iter()
            .map(|n| crate::testing::count_menu_entries(app, n))
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&app), [0; 6], "no menu yet");

    // Asked open, as the chevron opens it: the six, once each;
    // the third from the keys is Shade.
    app.set_wb_presets_shown(true);
    assert_eq!(shown(&app), [1; 6]);
    for _ in 0..3 {
        crate::testing::press(&app, Key::DownArrow);
    }
    crate::testing::press(&app, Key::Return);
    slint::platform::update_timers_and_animations();
    settle();
    assert_eq!(shown(&app), [0; 6], "the menu is away");
    assert_eq!(sliders(&app), (false, 7500.0, 0.003));

    // A click on the chevron, at the right end of the section's
    // Auto button (the Light section has an Auto too), opens it.
    let auto = crate::testing::by_id(&app, "WhiteBalanceSection::auto-button");
    crate::testing::click(
        &app,
        auto.0.x + auto.1.width - 12.0,
        auto.0.y + auto.1.height / 2.0,
    );
    assert_eq!(shown(&app), [1; 6], "the chevron opens it");
    crate::testing::press(&app, Key::Escape);
    slint::platform::update_timers_and_animations();
    assert_eq!(shown(&app), [0; 6]);

    // A picture: no chevron, no menu, and a preset asked for
    // anyway changes nothing.
    app.set_picture_open(true);
    app.set_wb_presets_shown(true);
    assert_eq!(shown(&app), [0; 6]);
    let was = sliders(&app);
    app.invoke_wb_preset("Tungsten".into());
    settle();
    assert_eq!(sliders(&app), was);
}

/// Each of the presets' six has its icon drawn beside its words, in
/// the column a menu's row keeps for one, in either theme. Fit's
/// zooms, which have none, leave that column bare, so the words of
/// every menu stand at the same place.
#[test]
fn each_white_balance_preset_has_its_icon_beside_it() {
    use i_slint_backend_testing::ElementHandle;
    crate::testing::drawing_backend();
    let app = window(1);
    app.window().set_size(slint::PhysicalSize::new(1500, 950));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::Resized {
            size: slint::LogicalSize::new(1500.0, 950.0),
        });
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    a_raw_up(&app, &state);
    settle();
    // The ink in each open menu entry's icon column, top to bottom:
    // the pixels that differ from the entry's own ground, read at its
    // left padding. An entry's place is the menu's own, so the menu's
    // place in the window is added to it.
    let inks = |app: &App| {
        use i_slint_core::window::PopupWindowLocation;
        use slint::private_unstable_api::re_exports::WindowInner;
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let origin = WindowInner::from_pub(app.window())
            .active_popups()
            .iter()
            .map(|p| match &p.location {
                PopupWindowLocation::ChildWindow(at) => (at.x, at.y),
                PopupWindowLocation::TopLevel(_) => panic!("a menu in a window of its own"),
            })
            .next_back();
        let Some((ox, oy)) = origin else {
            return Vec::new();
        };
        let shot = app.window().take_snapshot().expect("a drawing backend");
        let px = |x: f32, y: f32| shot.as_slice()[y as usize * shot.width() as usize + x as usize];
        let mut entries: Vec<_> = ElementHandle::find_by_element_type_name(app, "PopItem")
            .map(|e| (e.absolute_position(), e.size()))
            .collect();
        entries.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        entries
            .iter()
            .map(|(at, size)| {
                let (x0, y0) = (ox + at.x, oy + at.y);
                let ground = px(x0 + 3.0, y0 + size.height / 2.0);
                let mut ink = 0;
                for y in y0 as u32 + 2..(y0 + size.height) as u32 - 2 {
                    // The icon's column, `PopItem`'s first, 14 px in from 4.
                    for x in x0 as u32 + 5..x0 as u32 + 17 {
                        let p = px(x as f32, y as f32);
                        let far = |a: u8, b: u8| a.abs_diff(b) > 40;
                        if far(p.r, ground.r) || far(p.g, ground.g) || far(p.b, ground.b) {
                            ink += 1;
                        }
                    }
                }
                ink
            })
            .collect::<Vec<usize>>()
    };
    for theme in ["Charcoal", "Light"] {
        app.global::<crate::Theme>().set_name(theme.into());
        app.set_wb_presets_shown(true);
        let ink = inks(&app);
        assert_eq!(ink.len(), 6, "{theme}: the presets' six");
        assert!(
            ink.iter().all(|&n| n >= 12),
            "{theme}: an icon each, {ink:?}"
        );
        crate::testing::press(&app, slint::platform::Key::Escape);
        slint::platform::update_timers_and_animations();
        assert!(inks(&app).is_empty(), "{theme}: the menu is away");

        app.set_zoom_menu_shown(true);
        let ink = inks(&app);
        assert!(!ink.is_empty(), "{theme}: the zooms are open");
        assert!(ink.iter().all(|&n| n == 0), "{theme}: no icons, {ink:?}");
        crate::testing::press(&app, slint::platform::Key::Escape);
        slint::platform::update_timers_and_animations();
    }
}

/// The presets' menu keeps the keys as the zooms' does: the click that
/// closes it, on the strip or on the picture with the dropper in
/// hand, is no click; and after a pick Return and Space are the
/// window's, not Auto's.
#[test]
fn the_presets_menu_hands_the_keys_back() {
    use slint::platform::Key;
    use std::cell::Cell;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    a_raw_up(&app, &state);
    settle();
    let autos = Rc::new(Cell::new(0));
    let counted = autos.clone();
    app.on_wb_auto(move || counted.set(counted.get() + 1));
    let picks = Rc::new(Cell::new(0));
    let counted = picks.clone();
    app.on_pick_pressed(move |_, _| counted.set(counted.get() + 1));
    let chevron = || {
        let auto = crate::testing::by_id(&app, "WhiteBalanceSection::auto-button");
        crate::testing::click(
            &app,
            auto.0.x + auto.1.width - 12.0,
            auto.0.y + auto.1.height / 2.0,
        );
        // What every surface asks before taking a press: without
        // it the closing click below would be a click.
        assert!(app.get_menu_up(), "the menu took the keys' focus");
    };

    // Closed by a click on another frame: it stays on this one.
    chevron();
    let (x, y) = crate::testing::strip_cell(&app, 2);
    crate::testing::click(&app, x, y);
    assert!(!app.get_menu_up());
    assert_eq!(state.borrow().current, Some(0));

    // Closed by a click on the picture with the dropper in hand:
    // no neutral read.
    app.set_picking("White".into());
    chevron();
    crate::testing::click(&app, 600.0, 300.0);
    assert!(!app.get_menu_up());
    assert_eq!(picks.get(), 0, "the closing click picked nothing");
    app.set_picking("".into());

    // Daylight picked from the keys; then Return and Space press
    // no Auto.
    chevron();
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::press(&app, Key::Return);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    slint::platform::update_timers_and_animations();
    settle();
    assert_eq!(sliders(&app), (false, 5500.0, 0.003));
    crate::testing::press(&app, Key::Return);
    crate::testing::press(&app, " ");
    assert_eq!(autos.get(), 0, "the keys are not Auto's");
    assert_eq!(sliders(&app), (false, 5500.0, 0.003));
}

/// The masks list's Add menu, its People, and the Landscape menu keep the keys as
/// Fit's does: the keys take the focus before either opens, and
/// after a pick, or Escape, Space is not the button's again and an
/// arrow steps the frame.
#[test]
fn the_masks_menus_hand_the_keys_back() {
    use slint::platform::Key;
    use std::cell::RefCell;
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
    }
    {
        let st = state.borrow();
        crate::panel::edit::show_edit(&st, &st.develop.edit, &app, Some(0));
    }
    app.set_panel_tab("Masks".into());
    let steps = Rc::new(Cell::new(0));
    let counted = steps.clone();
    app.on_step(move |by, _| counted.set(counted.get() + by));
    let parts = Rc::new(RefCell::new(Vec::<String>::new()));
    let picked = parts.clone();
    app.on_add_part(move |label, _| picked.borrow_mut().push(label.into()));
    let finds = Rc::new(Cell::new(0));
    let counted = finds.clone();
    app.on_find_landscape(move |_| counted.set(counted.get() + 1));
    let kinds = Rc::new(RefCell::new(Vec::<String>::new()));
    let picked = kinds.clone();
    app.on_add_landscape(move |kind| picked.borrow_mut().push(kind.into()));
    let after_the_menu = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
        assert!(!app.get_menu_up(), "the menu is away");
    };
    let people_up = || crate::testing::count_menu_entries(&app, "Whole person");
    // People, from Add's menu under the mask's shapes.
    let open_people = || {
        crate::testing::click_id(&app, "AdjustmentsList::add-op-button");
        assert!(app.get_menu_up(), "the menu took the keys' focus");
        crate::testing::open_submenu(&app, &crate::i18n::text("People"));
        crate::testing::settle(&app);
    };

    // People: Whole person picked from the keys, then Space presses
    // no People and Right steps.
    open_people();
    assert_eq!(people_up(), 1, "the menu is up");
    crate::testing::press(&app, Key::Return);
    after_the_menu();
    assert_eq!(*parts.borrow(), ["Whole person"]);
    crate::testing::press(&app, " ");
    assert_eq!(people_up(), 0, "Space is not People's");
    crate::testing::press(&app, Key::RightArrow);
    assert_eq!(steps.get(), 1, "Right is the window's");

    // People put away with Escape: the same.
    open_people();
    crate::testing::press(&app, Key::Escape);
    after_the_menu();
    assert_eq!(app.get_panel_tab(), "Masks", "Esc only put the menu away");
    crate::testing::press(&app, " ");
    assert_eq!(people_up(), 0, "Space is not People's");
    crate::testing::press(&app, Key::RightArrow);
    assert_eq!(steps.get(), 2, "Right is the window's");
    assert_eq!(parts.borrow().len(), 1);

    // Landscape: picked from Add's menu, then the menu raised from
    // Rust once the answer is in, as `landscape::found` does.
    crate::testing::add_shape_from_list(&app, "Landscape");
    assert_eq!(finds.get(), 1);
    let offers = |words: &[&str]| {
        let words: Vec<slint::SharedString> = words.iter().map(|&w| w.into()).collect();
        slint::ModelRc::new(slint::VecModel::from(words))
    };
    app.set_landscape_offers(offers(&["Foliage 33%", "Water 17%"]));
    // The menu's offer of water, as Rust words it: data here.
    let water_offered = || {
        crate::testing::menu_entries(&app)
            .iter()
            .filter(|e| e.accessible_label().as_deref() == Some("Water 17%"))
            .count()
    };
    app.set_landscape_kinds(offers(&["Foliage", "Water"]));
    // The offer `found` leaves, which the menu's timer asks after
    // as it opens, a turn later.
    state.borrow_mut().develop.landscape_offer = Some(crate::panel::landscape::Pending {
        id: 1,
        mode: greycard_edit::mask::Mode::Add,
    });
    let raise = || {
        app.set_landscape_menu_shown(true);
        for _ in 0..2 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
            slint::platform::update_timers_and_animations();
        }
    };
    raise();
    assert_eq!(water_offered(), 1);
    assert!(app.get_menu_up(), "the menu took the keys' focus");
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::press(&app, Key::Return);
    after_the_menu();
    assert_eq!(*kinds.borrow(), ["Water"]);
    crate::testing::press(&app, " ");
    crate::testing::press(&app, Key::Return);
    assert_eq!(finds.get(), 1, "Space and Return are not Landscape's");
    crate::testing::press(&app, Key::RightArrow);
    assert_eq!(steps.get(), 3, "Right is the window's");

    // Landscape put away with Escape: the same.
    raise();
    assert_eq!(water_offered(), 1);
    assert!(app.get_menu_up(), "the menu took the keys' focus");
    crate::testing::press(&app, Key::Escape);
    after_the_menu();
    assert_eq!(water_offered(), 0);
    crate::testing::press(&app, Key::RightArrow);
    assert_eq!(steps.get(), 4, "Right is the window's");
    assert_eq!(kinds.borrow().len(), 1);
}

/// A new white chosen under As shot (a slider, Auto, the Neutral
/// dropper) turns it off and forgets the white it replaced; so
/// does another frame opened.
#[test]
fn a_new_white_or_another_frame_forgets_what_as_shot_replaced() {
    let app = window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let camera = a_raw_up(&app, &state);
    settle();
    let remembered = || state.borrow().develop.before_as_shot.is_some();

    // A slider.
    move_white(&app, 4000.0, 0.01);
    switch_as_shot(&app, true);
    assert!(remembered());
    move_white(&app, 7000.0, 0.01);
    assert!(!remembered());
    assert_eq!(sliders(&app), (false, 7000.0, 0.01));

    // Auto.
    switch_as_shot(&app, true);
    assert!(remembered());
    let grid: Vec<[f32; 3]> = (0..2000)
        .map(|i| {
            let level = 0.05 + 0.5 * i as f32 / 2000.0;
            [1.25 * level, level, 0.7 * level]
        })
        .collect();
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid, 40)));
    app.invoke_wb_auto();
    settle();
    assert!(!app.get_as_shot());
    assert!(!remembered());
    assert_ne!(app.get_temperature(), 7000.0);

    // The Neutral dropper.
    move_white(&app, 4000.0, 0.01);
    switch_as_shot(&app, true);
    assert!(remembered());
    assert_eq!(
        white_from_neutral(state.borrow_mut(), &app, [0.3, 0.3, 0.2]),
        Ok(())
    );
    settle();
    assert!(!app.get_as_shot());
    assert!(!remembered());
    assert_ne!(sliders(&app), (false, 4000.0, 0.01));

    // Another frame.
    move_white(&app, 4000.0, 0.01);
    switch_as_shot(&app, true);
    assert!(remembered());
    app.invoke_select(1);
    assert!(!remembered());
    // Back on the first, nothing to give back.
    app.invoke_select(0);
    state.borrow_mut().develop.as_shot_white = Some(camera);
    assert!(app.get_as_shot());
    switch_as_shot(&app, false);
    assert_ne!(sliders(&app), (false, 4000.0, 0.01));
}

/// A picture's As shot is the offset of none, and its switch gives
/// back the offset it replaced as a raw's gives back a light.
#[test]
fn a_pictures_as_shot_off_gives_back_its_offset() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, picture_and_raw());
    a_picture_up(&app, &state);
    settle();
    move_white(&app, 20.0, 0.005);
    switch_as_shot(&app, true);
    assert_eq!(sliders(&app), (true, 0.0, 0.0));
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::AsShot
    );
    switch_as_shot(&app, false);
    assert_eq!(sliders(&app), (false, 20.0, 0.005));
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::offset_of(20.0, 0.005_f32 as f64)
    );
}

/// The Light section's Auto sets the light sliders from the picture
/// through the history, as one step under its name: an undo takes
/// them back, and a second press changes nothing. Before the
/// frame's develop is up it does nothing.
#[test]
fn auto_light_sets_the_sliders_in_one_step() {
    use greycard_edit::auto::MIDDLE;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    // A frame a stop darker than Auto's middle, grey.
    let grid = || -> Vec<[f32; 3]> {
        (0..4000)
            .map(|i| {
                let stops = MIDDLE - 3.0 + 4.0 * (i as f32 + 0.5) / 4000.0;
                [0.18 * 2f32.powf(stops); 3]
            })
            .collect()
    };
    let line = |state: &Rc<Shared>| {
        let st = state.borrow();
        let l = &st.sidecars[0];
        (
            l.history.len(),
            l.current().light,
            l.current_label().map(String::from),
        )
    };
    let (steps, light, _) = line(&state);

    // Not this frame's develop yet: nothing moves.
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid(), 40)));
    app.invoke_light_auto();
    wait();
    assert_eq!(line(&state).0, steps);
    assert_eq!(app.get_exposure(), 0.0);
    AUTO_WHITE_GRID.with(|g| g.borrow_mut().take());
    {
        let mut st = state.borrow_mut();
        st.develop.shown_turn = Some((0, current_turn(&st)));
    }

    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid(), 40)));
    app.invoke_light_auto();
    wait();
    let (after, auto, label) = line(&state);
    assert_eq!(after, steps + 1);
    assert_eq!(label.as_deref(), Some(greycard_edit::history::AUTO_LIGHT));
    assert_ne!(auto, light, "the first press moved the sliders");
    assert!((auto.exposure - 1.0).abs() < 0.05, "{auto:?}");
    assert_eq!(app.get_exposure(), auto.exposure);
    assert_eq!(app.get_whites(), auto.tone.whites);
    assert_eq!(auto.tone.contrast, light.tone.contrast);

    // Again: the same picture gives the same sliders, no new step.
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid(), 40)));
    app.invoke_light_auto();
    wait();
    assert_eq!(line(&state).0, steps + 1);
    assert_eq!(line(&state).1, auto);

    app.invoke_undo();
    wait();
    assert_eq!(line(&state).1, light);
    assert_eq!(app.get_exposure(), light.exposure);
}

/// A frame on a window, its edit's film and the drawn picture's each as
/// a test says, for the Light section's Auto. On the engine's made
/// pack ([`auto_over`]).
struct AutoOver {
    app: App,
    state: Rc<Shared>,
    _worker: Rc<Worker>,
}

/// `f` over a frame, the engine's film pack the made one on this
/// thread.
fn auto_over(f: impl FnOnce(&AutoOver)) {
    let pack = greycard_engine::film::made_pack();
    greycard_engine::film::with_read(Some(Some(pack)), || {
        let app = window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        let over = AutoOver {
            app,
            state,
            _worker,
        };
        over.wait();
        f(&over);
        AUTO_WHITE_GRID.with(|g| g.borrow_mut().take());
    });
}

/// The made pack's negative on its paper, switched on.
fn made_film() -> greycard_edit::Film {
    greycard_edit::Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(-0.5),
        ..Default::default()
    }
}

impl AutoOver {
    fn wait(&self) {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
    }

    /// The edit's film, as the section leaves it, saved.
    fn edit_film(&self, film: &greycard_edit::Film) {
        self.state.borrow_mut().develop.edit.film = film.clone();
        crate::panel::film::show(&self.app, film);
        self.app.invoke_develop_changed();
        self.wait();
        assert_eq!(&self.state.borrow().sidecars[0].current().film, film);
    }

    /// The picture drawn, a frame a stop darker than Auto's middle, grey:
    /// `film`'s print of it, exposed at the baseline and `exposure`, or
    /// the scene where the film is off.
    fn draw(&self, film: &greycard_edit::Film, exposure: f32) {
        use greycard_edit::auto::MIDDLE;
        use greycard_render::finish::{BeforeFilm, FilmPrint, Guide, Source};
        let mut scene = greycard_core::WorkingImage::new(80, 50);
        for (i, px) in scene.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let stops = MIDDLE - 3.0 + 4.0 * (i as f32 + 0.5) / 4000.0;
            px.fill(0.18 * 2f32.powf(stops));
        }
        let mut st = self.state.borrow_mut();
        st.develop.shown_turn = Some((0, current_turn(&st)));
        let stock = greycard_engine::film::stock_here(film).expect("the film is known");
        let Some(stock) = stock else {
            st.develop.drawn_kind = Source::SCENE;
            st.develop.drawn_guide = Arc::new(Guide::NONE);
            let grid = scene.data.as_chunks::<3>().0.to_vec();
            AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid, 80)));
            return;
        };
        let stops = Source::SCENE.baseline(&Default::default()) + exposure;
        // The print, were it read: bright, so the Exposure would go down.
        AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((vec![[0.9; 3]; 4000], 80)));
        let print = FilmPrint::of(stops, FilmPrint::GREYS.map(|g| g.min(2.2)));
        let before = BeforeFilm::of(&scene, Source::SCENE, stock);
        st.develop.drawn_kind = Source::Film(print);
        st.develop.drawn_guide = Arc::new(Guide::NONE.with_before_film(before));
    }

    /// The history's steps, and the Light section of the last.
    fn line(&self) -> (usize, greycard_edit::Light) {
        let st = self.state.borrow();
        let l = &st.sidecars[0];
        (l.history.len(), l.current().light)
    }

    /// The steps a press of Auto adds.
    fn press(&self) -> usize {
        let before = self.line().0;
        self.app.invoke_light_auto();
        self.wait();
        self.line().0 - before
    }

    /// Auto waits while `drawn` is still up under an edit whose film is
    /// `film`, and sets the sliders once `film`'s own picture is.
    fn waits_for(&self, film: &greycard_edit::Film, drawn: &greycard_edit::Film) {
        self.edit_film(film);
        let light = self.line().1;
        self.draw(drawn, 0.0);
        assert_eq!(self.press(), 0, "{film:?} over {drawn:?}");
        assert_eq!(self.line().1, light);
        assert_eq!(self.app.get_exposure(), light.exposure);
        self.draw(film, 0.0);
        assert_eq!(self.press(), 1, "{film:?}");
    }
}

/// Auto with Film on reads the scene the film printed, which comes with
/// the print, and never the print: it sets the Exposure it sets with no
/// film, in one step, and a second press, with the print at that
/// exposure, changes nothing. A picture's under a film, or a print with
/// no scene beside it, leaves the sliders where they are.
#[test]
fn auto_light_reads_the_scene_under_a_film() {
    use greycard_render::finish::{BeforeFilm, Guide, Source};
    auto_over(|over| {
        let film = made_film();
        over.edit_film(&film);
        let light = over.line().1;
        over.draw(&film, 0.0);
        let print = over.state.borrow().develop.drawn_guide.clone();
        let stock = print.before_film.as_ref().unwrap().stock().clone();
        let white = greycard_core::WorkingImage::new(8, 8);
        let picture = BeforeFilm::of(&white, Source::Display, stock);
        for guide in [Guide::NONE, Guide::NONE.with_before_film(picture)] {
            over.state.borrow_mut().develop.drawn_guide = Arc::new(guide);
            assert_eq!(over.press(), 0);
        }
        over.draw(&film, 0.0);
        assert_eq!(over.press(), 1);
        let auto = over.line().1;
        assert_eq!(
            over.state.borrow().sidecars[0].current_label(),
            Some(greycard_edit::history::AUTO_LIGHT)
        );
        assert!((auto.exposure - 1.0).abs() < 0.05, "{auto:?}");
        assert_eq!(over.app.get_exposure(), auto.exposure);
        assert_eq!(over.app.get_whites(), auto.tone.whites);
        assert_eq!(auto.tone.contrast, light.tone.contrast);

        over.draw(&film, auto.exposure);
        assert_eq!(over.press(), 0);
        assert_eq!(over.line().1, auto);

        over.app.invoke_undo();
        over.wait();
        assert_eq!(over.line().1, light);
    });
}

/// Film just switched on, the scene still drawn: its tones are not set
/// on the print to come.
#[test]
fn auto_light_waits_for_a_film_switched_on() {
    auto_over(|over| over.waits_for(&made_film(), &Default::default()));
}

/// Film just switched off, its print still drawn: the print's tones are
/// not set on the scene to come.
#[test]
fn auto_light_waits_for_a_film_switched_off() {
    let off = greycard_edit::Film {
        enabled: false,
        ..made_film()
    };
    auto_over(|over| {
        over.edit_film(&made_film());
        over.waits_for(&off, &made_film());
    });
}

/// Another film, paper, filter, or print exposure chosen, the last one's
/// print still drawn.
#[test]
fn auto_light_waits_for_another_film() {
    let with = |change: fn(&mut greycard_edit::Film)| {
        let mut film = made_film();
        change(&mut film);
        film
    };
    for film in [
        with(|f| f.negative = "test_slide".into()),
        with(|f| f.paper = "test_film".into()),
        with(|f| f.filter = greycard_edit::LensFilter::Red),
        with(|f| f.exposure = 0.5),
    ] {
        auto_over(|over| over.waits_for(&film, &made_film()));
    }
}

/// A press of Auto over the Original brings the edit back, as any change
/// does, and sets the sliders. With a film on, the Original's scene is
/// not the edit's print: the edit comes back, and the next press, over
/// its print, sets them.
#[test]
fn auto_light_over_the_original_brings_the_edit_back() {
    auto_over(|over| {
        let original = || {
            over.draw(&Default::default(), 0.0);
            over.state.borrow_mut().develop.original.on = true;
            over.app.set_original_on(true);
        };
        let edit_shows = || !over.app.get_original_on() && !over.state.borrow().develop.original.on;
        original();
        assert_eq!(over.press(), 1);
        assert!(edit_shows());
        let auto = over.line().1;
        assert!((auto.exposure - 1.0).abs() < 0.05, "{auto:?}");
        assert_eq!(over.app.get_exposure(), auto.exposure);

        over.app.invoke_undo();
        over.wait();
        over.edit_film(&made_film());
        original();
        assert_eq!(over.press(), 0);
        assert!(edit_shows());
        over.draw(&made_film(), 0.0);
        assert_eq!(over.press(), 1);
    });
}

/// Auto white balance with Film on reads the scene the film printed, not
/// the print: the white is the one it sets with no film, and a second
/// press finds it again. A print with no scene beside it is not read.
#[test]
fn auto_white_balance_reads_the_scene_under_a_film() {
    use greycard_core::WorkingImage;
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    use greycard_render::finish::{BeforeFilm, FilmPrint, Guide, PrintedOn, Source};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let frame = daylight_frame();
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    // A scene in a warm light, and a print of it as grey as a black and
    // white film's.
    let mut scene = WorkingImage::new(40, 50);
    for (i, px) in scene.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let level = 0.05 + 0.5 * i as f32 / 2000.0;
        *px = [1.25 * level, level, 0.7 * level];
    }
    let grid = scene.data.as_chunks::<3>().0.to_vec();
    let print = || (vec![[0.4; 3]; 2000], 40);
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
        st.develop.frame = Some((Arc::new(frame), Box::new(profile)));
        st.develop.shown_turn = Some((0, current_turn(&st)));
    }
    let press = |drawn: Source, guide: Guide, texture: (Vec<[f32; 3]>, usize)| {
        app.set_as_shot(true);
        {
            let mut st = state.borrow_mut();
            st.develop.drawn_kind = drawn;
            st.develop.drawn_guide = Arc::new(guide);
        }
        AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some(texture));
        app.invoke_wb_auto();
        AUTO_WHITE_GRID.with(|g| g.borrow_mut().take());
        (app.get_as_shot(), app.get_temperature(), app.get_tint())
    };
    let film = Source::Film(FilmPrint::of(0.8, FilmPrint::GREYS.map(|g| g.min(2.2))));
    // Whatever it was printed on: the scene's white is its own.
    let stock = PrintedOn::default;
    let under = || Guide::NONE.with_before_film(BeforeFilm::of(&scene, Source::SCENE, stock()));

    let want = press(Source::SCENE, Guide::NONE, (grid, 40));
    assert!(!want.0);
    assert!((f64::from(want.1)) < shot.temp_tint.cct - 500.0, "{want:?}");
    assert_eq!(press(film, under(), print()), want);
    assert_eq!(press(film, under(), print()), want, "again");
    assert!(press(film, Guide::NONE, print()).0, "the print is not read");
}

/// The Neutral dropper with Film on reads the scene: Film is off in the
/// picture while it is out, a click waits for that develop, and putting
/// it down brings the film back. With Film off it asks for no develop.
/// A mask's does the same: its white goes on before the film too.
#[test]
fn the_neutral_dropper_reads_the_scene_under_a_film() {
    use crate::panel::edit::edit_to_develop;
    use crate::panel::startup::land_pending;
    use crate::worker::{FillReport, LearnedReport};
    let (app, state, _worker) = a_frame_with_a_mask();
    let land = || {
        crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
        land_pending(&mut state.borrow_mut(), &app);
    };
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::DEBOUNCE_MS + 50,
        ));
        land();
    };
    let generation = || state.borrow().develop.generation;
    let film_shown = || {
        edit_to_develop(&app, &state.borrow().develop.edit)
            .film
            .enabled
    };
    crate::testing::click_panel_tab(&app, "Develop");
    settle();

    // Film off: any develop of the frame will do.
    let asked = generation();
    app.invoke_pick_started("White".into());
    assert_eq!(generation(), asked);
    assert!(dropper_develop_current(&state.borrow(), "White"));
    assert_eq!(app.get_status(), "click something neutral; Esc to finish");
    app.invoke_stop_placing();

    app.set_film_enabled(true);
    app.invoke_develop_changed();
    settle();
    assert!(state.borrow().develop.edit.film.enabled);
    assert!(film_shown());
    let asked = generation();
    app.invoke_pick_started("White".into());
    assert_eq!(generation(), asked + 1, "at once");
    assert!(!film_shown(), "the film is off while picking");
    assert!(state.borrow().develop.edit.film.enabled, "not in the edit");
    app.invoke_pick_pressed(30.0, 20.0);
    assert_eq!(app.get_status(), "white balance: wait for the develop");
    land();
    assert_eq!(
        app.get_status(),
        "Film is off while picking; click something neutral; Esc to finish"
    );
    assert!(dropper_develop_current(&state.borrow(), "White"));

    // Put down, or left behind by another tab: the film is back.
    let asked = generation();
    app.invoke_stop_placing();
    assert!(film_shown());
    settle();
    assert!(generation() > asked, "the film's develop");
    app.invoke_pick_started("White".into());
    land();
    let asked = generation();
    crate::testing::click_panel_tab(&app, "Masks");
    assert_eq!(app.get_picking(), "");
    settle();
    assert!(generation() > asked, "the film's develop, off the tab");

    // A mask's own.
    if state.borrow().develop.target.is_none() {
        app.invoke_target_changed(1);
    }
    settle();
    let asked = generation();
    app.invoke_pick_started("White".into());
    assert_eq!(app.get_picking(), "White");
    assert_eq!(generation(), asked + 1, "at once");
    assert!(!film_shown(), "a mask's white goes on before the film");
    assert!(!dropper_develop_current(&state.borrow(), "White"));
    land();
    assert_eq!(
        app.get_status(),
        "Film is off while picking; click something neutral; Esc to finish"
    );
    assert!(dropper_develop_current(&state.borrow(), "White"));
    let asked = generation();
    app.invoke_stop_placing();
    assert!(film_shown());
    settle();
    assert!(generation() > asked, "the film's develop, off the mask's");
}

/// A Color mask's dropper with Film on reads the scene, as the mask
/// does: Film is off in the picture while it is out, a click waits for
/// that develop, and putting it down brings the film back. With Film off
/// it asks for no develop.
#[test]
fn the_color_masks_dropper_reads_the_scene_under_a_film() {
    use crate::panel::edit::edit_to_develop;
    use crate::panel::startup::land_pending;
    use crate::worker::{FillReport, LearnedReport};
    let (app, state, _worker) = a_frame_with_a_mask();
    let land = || {
        crate::testing::land_develop(&app, &state, LearnedReport::Off, FillReport::default());
        land_pending(&mut state.borrow_mut(), &app);
    };
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::DEBOUNCE_MS + 50,
        ));
        land();
    };
    let generation = || state.borrow().develop.generation;
    let film_shown = || {
        edit_to_develop(&app, &state.borrow().develop.edit)
            .film
            .enabled
    };
    if state.borrow().develop.target.is_none() {
        app.invoke_target_changed(1);
    }
    settle();

    // Film off: any develop of the frame will do.
    let asked = generation();
    app.invoke_pick_started("Range".into());
    assert_eq!(app.get_picking(), "Range");
    assert_eq!(generation(), asked);
    assert!(dropper_develop_current(&state.borrow(), "Range"));
    assert_eq!(
        app.get_status(),
        "click a color to center the mask's hue on it; Esc to finish"
    );
    app.invoke_stop_placing();

    app.set_film_enabled(true);
    app.invoke_develop_changed();
    settle();
    assert!(film_shown());
    let asked = generation();
    app.invoke_pick_started("Range".into());
    assert_eq!(generation(), asked + 1, "at once");
    assert!(!film_shown(), "the film is off while picking");
    assert!(state.borrow().develop.edit.film.enabled, "not in the edit");
    assert!(!dropper_develop_current(&state.borrow(), "Range"));
    app.invoke_pick_pressed(30.0, 20.0);
    assert_eq!(app.get_status(), "color range: wait for the develop");
    land();
    assert_eq!(
        app.get_status(),
        "Film is off while picking; click a color to center the mask's hue on it; Esc to finish"
    );
    assert!(dropper_develop_current(&state.borrow(), "Range"));

    let asked = generation();
    app.invoke_stop_placing();
    assert!(film_shown());
    settle();
    assert!(generation() > asked, "the film's develop");
}

/// A Color mask with Film on, its shape just added and its dropper in
/// hand, the develop with the film off landed.
fn a_color_shape_under_a_film(app: &App, state: &Rc<Shared>) {
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    rested(app, state);
    app.invoke_add_shape("Color".into(), "Add".into());
    assert_eq!(app.get_picking(), "Range");
    rested(app, state);
    assert!(!film_sent(app, state), "the film is off while picking");
}

/// The debounce over, and what it sent landed.
fn rested(app: &App, state: &Rc<Shared>) {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::DEBOUNCE_MS + 50,
    ));
    crate::testing::land_develop(
        app,
        state,
        crate::worker::LearnedReport::Off,
        crate::worker::FillReport::default(),
    );
    crate::panel::startup::land_pending(&mut state.borrow_mut(), app);
}

/// Whether a develop sent now has the film on.
fn film_sent(app: &App, state: &Rc<Shared>) -> bool {
    crate::panel::edit::edit_to_develop(app, &state.borrow().develop.edit)
        .film
        .enabled
}

/// The Color mask's dropper goes down with what it was picking for, and
/// the film comes back: the shape undone or deleted, another shape
/// or the mask itself chosen, a shape added, or the mask deleted or copied.
#[test]
fn the_color_masks_dropper_goes_with_its_shape() {
    type Route = (&'static str, fn(&App));
    let routes: [Route; 9] = [
        ("undone", |app| app.invoke_undo()),
        ("the shape deleted", |app| app.invoke_delete_shape_at(1)),
        ("another shape chosen", |app| {
            app.invoke_component_changed(0)
        }),
        ("the mask itself chosen", |app| {
            app.invoke_target_changed(app.get_target())
        }),
        ("a shape added", |app| {
            app.invoke_add_shape("Luminance".into(), "Add".into())
        }),
        ("the mask deleted", crate::testing::delete_mask),
        ("all masks deleted", |app| {
            app.invoke_mask_action(crate::MaskAction::DeleteAll, 0)
        }),
        ("the mask duplicated", |app| app.invoke_mask_duplicated(0)),
        ("the mask duplicated and inverted", |app| {
            app.invoke_mask_action(crate::MaskAction::DuplicateInvert, 0)
        }),
    ];
    for (what, go) in routes {
        let (app, state, _worker) = a_frame_with_a_mask();
        let saved = || {
            let mut st = state.borrow_mut();
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            crate::panel::edit::save_edit(&mut st, edit);
        };
        app.invoke_add_shape("Luminance".into(), "Add".into());
        app.set_film_enabled(true);
        app.invoke_develop_changed();
        saved();
        a_color_shape_under_a_film(&app, &state);
        saved();
        let asked = state.borrow().develop.generation;
        go(&app);
        assert_eq!(app.get_picking(), "", "{what}");
        assert!(film_sent(&app, &state), "{what}");
        rested(&app, &state);
        assert!(state.borrow().develop.generation > asked, "{what}");
    }
}

/// A dropper whose button stays on the panel stays in hand: another mask
/// deleted, the mask inverted, or its row clicked while Color is its only
/// shape, whose settings that row shows.
#[test]
fn the_color_masks_dropper_stays_with_its_shape() {
    type Route = (&'static str, fn(&App));
    let routes: [Route; 3] = [
        ("another mask deleted", |app| {
            app.invoke_mask_action(crate::MaskAction::Delete, 0)
        }),
        ("the mask inverted", |app| {
            app.invoke_mask_action(crate::MaskAction::Invert, 1)
        }),
        ("its own row clicked", |app| {
            app.invoke_target_changed(app.get_target())
        }),
    ];
    for (what, go) in routes {
        let (app, state, _worker) = a_frame_with_a_mask();
        app.invoke_add_shape("Luminance".into(), "Add".into());
        app.invoke_new_mask();
        a_color_shape_under_a_film(&app, &state);
        go(&app);
        assert_eq!(app.get_picking(), "Range", "{what}");
        assert!(!film_sent(&app, &state), "{what}");
    }
}

/// A Color pick under a film reads the scene's color, not the print's
/// on screen when the dropper was taken up; and its word on a color
/// nearly grey is still there once the film's develop lands. Skipped
/// without a GPU to sample.
#[test]
fn a_color_pick_under_a_film_reads_the_scene() {
    use crate::render::Renderer;
    let Some((device, queue)) = greycard_viewport::testing::device("range_film") else {
        return;
    };
    let (app, state, _worker) = hover_frame(1.0);
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    let (w, h) = (192usize, 128usize);
    let show = |color: [f32; 3]| {
        let mut renderer = Renderer::new(&device, &queue);
        renderer.upload(&greycard_render::halves::Halves::from_image(
            &greycard_core::image::WorkingImage {
                width: w,
                height: h,
                data: color.repeat(w * h),
            },
            None,
        ));
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(renderer);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.source_size = (w as u32, h as u32);
        st.develop.image_size = (w as u32, h as u32);
        st.develop.center = (w as f32 / 2.0, h as f32 / 2.0);
    };
    // The landing's own picture is empty, so no renderer takes it up.
    let lands = || {
        state.borrow_mut().develop.renderer = None;
        rested(&app, &state);
    };
    let hue = |color: [f32; 3]| finish::sample(color, None, 0.0).hue();
    let (print, scene) = ([0.1f32, 0.2, 0.5], [0.5f32, 0.2, 0.1]);
    crate::testing::click_panel_tab(&app, "Masks");
    app.invoke_new_mask();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    lands();
    app.invoke_add_shape("Color".into(), "Add".into());
    assert_eq!(app.get_picking(), "Range");
    show(print);
    let (mx, my) = view_middle(&app);
    let before = app.get_range_hue();
    app.invoke_pick_pressed(mx, my);
    assert_eq!(app.get_status(), "color range: wait for the develop");
    assert_eq!(app.get_range_hue(), before, "nothing read off the print");
    lands();
    show(scene);
    app.invoke_pick_pressed(mx, my);
    assert_eq!(app.get_picking(), "", "one pick");
    let apart = (app.get_range_hue() - hue(scene)).abs();
    assert!(apart < 1.0, "{} is not the scene's", app.get_range_hue());
    assert!((hue(print) - hue(scene)).abs() > 30.0);
    lands();

    app.invoke_pick_started("Range".into());
    lands();
    show([0.3, 0.3, 0.3]);
    let asked = state.borrow().develop.generation;
    app.invoke_pick_pressed(mx, my);
    assert_eq!(state.borrow().develop.generation, asked + 1, "at once");
    assert!(film_sent(&app, &state));
    let said = app.get_status();
    assert!(said.contains("nearly grey"), "{said}");
    lands();
    assert_eq!(state.borrow().develop.generation, asked + 1, "one develop");
    assert_eq!(app.get_status(), said, "the develop leaves the word");
}

/// Into Cull drawn developed with the Neutral dropper out: the frame
/// stays on screen, so the film it had off is developed again, and the
/// mode is not left for it.
#[test]
fn cull_drawn_developed_brings_the_film_back_from_the_dropper() {
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
    state.borrow_mut().develop.edit.film.enabled = true;
    app.set_film_enabled(true);
    let enter = || {
        crate::panel::cull::enter_developed(&mut state.borrow_mut(), &app);
        assert!(state.borrow().culling.developed.is_some());
        state.borrow().develop.generation
    };
    // Nothing in hand: the develop on screen stands.
    let asked = state.borrow().develop.generation;
    assert_eq!(enter(), asked);
    crate::panel::cull::leave_developed(&mut state.borrow_mut(), &app);

    app.invoke_pick_started("White".into());
    let asked = state.borrow().develop.generation;
    assert_eq!(enter(), asked + 1);
    assert_eq!(app.get_picking(), "");
    crate::WORKER.with(|w| *w.borrow_mut() = None);
}

/// Auto is a button in the Light section's header, 12 px after the
/// title, there for the picture and not for a mask, whose light it
/// does not set: shown only while the section is open, and a click on
/// it folds nothing, dimmed on a picture that is no raw or not.
#[test]
fn auto_light_is_a_button_in_the_light_header() {
    use greycard_edit::auto::MIDDLE;
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    {
        let mut st = state.borrow_mut();
        st.develop.shown_turn = Some((0, current_turn(&st)));
    }
    app.set_raw_input(true);
    let light = state.borrow().sidecars[0].current().light;

    // The white balance has an Auto of its own above: the Light
    // section's is in its header, within the header's row, 12 px after
    // the title and clear of the reset's room and the switch.
    app.set_collapsed_light(false);
    let auto_id = "Section::action-button";
    // The slider first: each lookup scrolls the panel as it needs, and
    // the header's two last, so the click below lands where they are.
    let (exposure, _) = crate::testing::by_id(&app, "LightSection::exposure");
    let (head, head_size) = crate::testing::header(&app, "LightSection");
    let (at, size) = crate::testing::section_bounds(&app, "LightSection", auto_id);
    assert!(
        at.y >= head.y && at.y + size.height <= head.y + head_size.height,
        "the Auto within the header"
    );
    assert!(head.y + head_size.height <= exposure.y, "above the sliders");
    let switch = crate::testing::section_part(&app, "LightSection", "Section::header-switch")
        .expect("the Light section's switch")
        .absolute_position();
    assert!(
        at.x + size.width + 24.0 <= switch.x,
        "the reset's room between Auto and the switch"
    );
    let title = crate::testing::section_part(&app, "LightSection", "Section::title-words")
        .expect("the Light section's title");
    let title_end = title.absolute_position().x + title.size().width;
    assert!(
        (at.x - title_end - 12.0).abs() < 1.0,
        "12 px after the title: {title_end} {at:?}"
    );
    // Folded, the section has no Auto: it would change sliders out of
    // sight. Each look brings the header into the panel's view first,
    // as a lookup after a settle may not find the section otherwise.
    app.set_collapsed_light(true);
    crate::testing::settle(&app);
    crate::testing::header(&app, "LightSection");
    assert!(
        crate::testing::section_part(&app, "LightSection", auto_id).is_none(),
        "no Auto with Light folded"
    );
    app.set_collapsed_light(false);
    crate::testing::settle(&app);
    crate::testing::header(&app, "LightSection");
    let (at, size) = crate::testing::section_bounds(&app, "LightSection", auto_id);
    let grid: Vec<[f32; 3]> = (0..4000)
        .map(|i| {
            let stops = MIDDLE - 3.0 + 4.0 * (i as f32 + 0.5) / 4000.0;
            [0.18 * 2f32.powf(stops); 3]
        })
        .collect();
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((grid, 40)));
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    wait();
    let auto = state.borrow().sidecars[0].current().light;
    assert_ne!(auto, light, "the click moved the sliders");
    assert!((auto.exposure - 1.0).abs() < 0.05, "{auto:?}");
    assert_eq!(app.get_exposure(), auto.exposure);
    assert!(!app.get_collapsed_light(), "the click folded nothing");

    // A picture that is no raw: Auto dimmed, and a click on it neither
    // moves the sliders nor falls through to the header's fold.
    app.set_raw_input(false);
    crate::testing::settle(&app);
    crate::testing::header(&app, "LightSection");
    let (at, size) = crate::testing::section_bounds(&app, "LightSection", auto_id);
    let before = state.borrow().sidecars[0].current().light;
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    wait();
    assert!(!app.get_collapsed_light(), "the dimmed Auto folded nothing");
    assert_eq!(state.borrow().sidecars[0].current().light, before);

    // A mask's Light section has no Auto, and its white balance
    // none either.
    app.set_panel_tab("Masks".into());
    app.invoke_tab_changed("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    assert_eq!(app.get_target(), 1);
    let (blacks, _) = crate::testing::by_id(&app, "LightSection::blacks-slider");
    let panel = ElementHandle::find_by_element_id(&app, "App::panel-view")
        .next()
        .expect("the panel's view")
        .absolute_position();
    assert!(blacks.x >= panel.x);
    let autos = crate::testing::count_id(&app, auto_id)
        + crate::testing::count_id(&app, "WhiteBalanceSection::auto-button");
    assert_eq!(autos, 0);
}

/// A monochrome raw's masks' whites and the global slider's preview
/// move nothing: every white is the identity on it.
#[test]
fn no_white_moves_a_monochrome_raw_on_the_panel() {
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let frame = greycard_core::RawFrame {
        layout: greycard_core::raw::SensorLayout::Monochrome,
        as_shot_coefficients: Some([1.0; 3]),
        calibrations: Vec::new(),
        ..daylight_frame()
    };
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    let mut st = state.borrow_mut();
    st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
    st.develop.frame = Some((Arc::new(frame), Box::new(profile)));
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let shift = crate::panel::color::local_white_shift(&mut st, (false, 3000.0, 0.01)).unwrap();
    let lamp = greycard_edit::white::LocalWhite::Absolute {
        temperature: 2500.0,
        tint: -0.01,
    };
    assert_eq!(shift.local(&lamp), Some(identity));
    let preview = crate::panel::color::preview_white(&mut st, (false, 3000.0, 0.01));
    for (r, row) in preview.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            assert!(
                (v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-6,
                "{preview:?}"
            );
        }
    }
}

/// A picture held up while the next frame develops keeps its own
/// masks' white balances: the frame, its profile and the develop's
/// white move on to the next file before its develop lands, and the
/// held picture's masks must not flash back to the global's white.
#[test]
fn a_held_picture_keeps_its_masks_whites() {
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let frame = daylight_frame();
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    let mut st = state.borrow_mut();
    st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
    st.develop.frame = Some((Arc::new(frame), Box::new(profile)));
    let own = crate::panel::color::local_white_shift(&mut st, (true, 0.0, 0.0)).expect("a raw's");
    // An offset is from the panel's white: As shot, the develop's
    // own; a global slider ahead of the develop, that slider's,
    // with the develop's gains and matrix kept.
    assert_eq!(own.global, shot.temp_tint);
    let ahead = crate::panel::color::local_white_shift(&mut st, (false, 6100.0, 0.001)).unwrap();
    assert_eq!(ahead.global.cct, 6100.0);
    assert_eq!(ahead.global.duv, 0.001f32 as f64);
    assert_eq!(ahead.camera(), own.camera());
    let own = crate::panel::color::local_white_shift(&mut st, (true, 0.0, 0.0)).unwrap();
    // The next file chosen: the picture held, the frame gone and
    // the develop's white not yet the next one's.
    st.develop.held = Some(st.develop.edit.clone());
    st.develop.frame = None;
    st.develop.base_white = None;
    let held =
        crate::panel::color::local_white_shift(&mut st, (true, 0.0, 0.0)).expect("the held one's");
    assert_eq!(held.camera(), own.camera());
    // Its develop landed: the next frame's own, here none.
    st.develop.held = None;
    assert!(crate::panel::color::local_white_shift(&mut st, (true, 0.0, 0.0)).is_none());
    st.develop.held = Some(st.develop.edit.clone());
    assert!(crate::panel::color::local_white_shift(&mut st, (true, 0.0, 0.0)).is_none());
}

/// A mask's own white balance on the panel: switched on it starts
/// at the global's white, As shot read as its kelvin and Duv, and
/// the Neutral dropper on the Masks tab sets the mask's and leaves
/// the global's alone.
/// A daylight frame open with one mask, "Lamp", chosen on the Masks
/// tab: the frame's As shot white as a temperature and tint.
/// The open frame as a picture whose develop has landed at As
/// shot: its own white D65, the sliders at the offset of zero.
fn a_picture_up(app: &App, state: &Rc<Shared>) -> greycard_core::TempTint {
    app.invoke_select(0);
    let own = greycard_core::picture::white_temp_tint(greycard_core::illuminant::D65);
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(WhiteBase {
            clip: 1.0,
            picture: Some((own, own)),
            ..WhiteBase::IDENTITY
        });
        st.develop.frame = None;
        st.develop.shown_turn = Some((0, current_turn(&st)));
        st.develop.as_shot_white = Some((0.0, 0.0));
    }
    app.set_raw_input(false);
    // As the decode's landing sets them, from the picture's white.
    let ((m0, m1), (d0, d1)) = greycard_edit::white::picture_offset_range(own);
    app.set_picture_mired_min(m0 as f32);
    app.set_picture_mired_max(m1 as f32);
    app.set_picture_tint_min(d0 as f32);
    app.set_picture_tint_max(d1 as f32);
    app.set_panel_tab("Develop".into());
    app.set_as_shot(true);
    app.set_temperature(0.0);
    app.set_tint(0.0);
    own
}

/// A JPEG and a raw beside it, in a directory that does not exist.
fn picture_and_raw() -> Vec<std::path::PathBuf> {
    ["IMG_0000.JPG", "IMG_0001.CR3"]
        .iter()
        .map(|f| std::path::PathBuf::from("/nowhere").join(f))
        .collect()
}

/// A picture's WHITE BALANCE is live, its sliders an offset from
/// the picture's own white read in mired and Duv: a drag is an
/// offset in the edit and one step; the double-click puts a slider
/// back to none; As shot is the offset of zero; the dropper and
/// Auto store the offset that makes the pick grey, the preview
/// moves the picture on the GPU from the light it was developed at,
/// and a raw's section reads as it did.
#[test]
fn a_pictures_white_balance_is_an_offset_from_its_own_white() {
    use greycard_edit::white::{adaptation, picture_light};
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, picture_and_raw());
    let own = a_picture_up(&app, &state);
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    assert!(app.get_picture_open());
    let temperature_says = || {
        crate::testing::all_by_id(&app, "WhiteBalanceSection::temperature-slider")
            .first()
            .and_then(|e| e.accessible_value())
            .map(|v| v.to_string())
    };
    assert_eq!(temperature_says().as_deref(), Some("+0 mired"));
    let steps = state.borrow().sidecars[0].history.len();
    // The span reaches the panel's lights from D65: about -346 to
    // +70 mired.
    let (m0, m1) = (app.get_picture_mired_min(), app.get_picture_mired_max());
    assert!(
        (-347.0..-345.0).contains(&m0) && (70.0..71.0).contains(&m1),
        "{m0} {m1}"
    );
    // A drag from where none is on the track.
    let (at, size) = crate::testing::by_id(&app, "WhiteBalanceSection::temperature-slider");
    let (left, right) = (at.x + 68.0, at.x + size.width - 60.0);
    let x = left + (0.0 - m0) / (m1 - m0) * (right - left);
    let y = at.y + size.height / 2.0;
    crate::testing::drag(&app, &[(x, y), (x + 5.0, y), (x + 20.0, y)]);
    wait();
    assert!(!app.get_as_shot());
    let mired = app.get_temperature();
    assert!(mired > 0.0 && mired <= m1, "{mired}");
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::Offset {
            mired: mired as f64,
            tint: 0.0
        }
    );
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    let shown = format!("+{} mired", mired.round());
    assert_eq!(temperature_says(), Some(shown.clone()), "{shown}");
    // The preview: from the light developed at to the sliders'.
    let light = picture_light(
        &WhiteBalance::Offset {
            mired: mired as f64,
            tint: 0.0,
        },
        own,
    )
    .unwrap();
    let preview = crate::panel::color::preview_white(&mut state.borrow_mut(), (false, mired, 0.0));
    assert_eq!(preview, adaptation(own, light).unwrap());
    // The double-click: the slider alone back to none, As shot
    // left off; both at none is As shot, the offset of zero.
    slint::platform::update_timers_and_animations();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(600));
    slint::platform::update_timers_and_animations();
    let (at, size) = crate::testing::by_id(&app, "WhiteBalanceSection::temperature-slider");
    let (x, y) = (at.x + 30.0, at.y + size.height / 2.0);
    crate::testing::click(&app, x, y);
    crate::testing::click(&app, x, y);
    wait();
    assert_eq!((app.get_temperature(), app.get_tint()), (0.0, 0.0));
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::AsShot
    );

    // The dropper on a warm patch: the offset that makes it grey,
    // toward the lower kelvin, and the develop's light is shown.
    white_from_neutral(state.borrow_mut(), &app, [0.4, 0.3, 0.2]).unwrap();
    assert!(!app.get_as_shot());
    let (m, d) = (app.get_temperature(), app.get_tint());
    assert!(m < 0.0, "a warm patch wants a warmer light: {m}");
    let edit = read_edit(&app, &state.borrow().develop.edit, None);
    let light = picture_light(&edit.white_balance, own).unwrap();
    let grey = greycard_core::color::apply3(&adaptation(own, light).unwrap(), [0.4, 0.3, 0.2]);
    let mean = (grey[0] + grey[1] + grey[2]) / 3.0;
    assert!(
        grey.iter().all(|v| (v - mean).abs() < 2e-3),
        "{grey:?} at {m} {d}"
    );

    // Auto from a picture all of one warm cast, from As shot and
    // from the dropper's light: the same offset both times.
    app.set_as_shot(true);
    app.set_temperature(0.0);
    app.set_tint(0.0);
    let cast = vec![[0.36f32, 0.3, 0.22]; 1000];
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((cast.clone(), 40)));
    app.invoke_wb_auto();
    let first = (app.get_temperature(), app.get_tint());
    assert!(first.0 < 0.0, "{first:?}");
    // Developed at the first answer, the cast is the first answer's
    // picture: a second press finds the same light.
    let at = picture_light(
        &WhiteBalance::Offset {
            mired: first.0 as f64,
            tint: first.1 as f64,
        },
        own,
    )
    .unwrap();
    state.borrow_mut().develop.base_white = Some(WhiteBase {
        clip: 1.0,
        picture: Some((own, at)),
        ..WhiteBase::IDENTITY
    });
    let m = adaptation(own, at).unwrap();
    let shown: Vec<[f32; 3]> = cast
        .iter()
        .map(|px| greycard_core::color::apply3(&m, *px))
        .collect();
    AUTO_WHITE_GRID.with(|g| *g.borrow_mut() = Some((shown, 40)));
    app.invoke_wb_auto();
    let second = (app.get_temperature(), app.get_tint());
    assert!(
        (second.0 - first.0).abs() < 0.5 && (second.1 - first.1).abs() < 1e-4,
        "{first:?} then {second:?}"
    );
}

/// The kind the sliders are read as is the open file's, by its
/// name, from the moment it is chosen: a raw chosen after a picture
/// and moved before its develop lands takes a light, never an
/// offset, and a picture chosen after a raw takes an offset. A
/// picture holding a kelvin light (a paste from before) shows As
/// shot, and showing it writes nothing.
#[test]
fn the_sliders_are_read_as_the_open_files_kind_before_its_develop() {
    let app = window(2);
    let (state, _worker) = crate::testing::state_for(&app, picture_and_raw());
    a_picture_up(&app, &state);
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    // The raw chosen; its decode has not landed, so the last
    // decode's word (a picture) and its develop still stand.
    app.invoke_select(1);
    assert!(!app.get_raw_input(), "the last decode's, still");
    assert!(!app.get_picture_open());
    app.set_as_shot(false);
    app.set_temperature(4300.0);
    app.invoke_develop_changed();
    wait();
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::Custom {
            temperature: 4300.0,
            tint: 0.0
        }
    );
    // And back to the picture, before its develop: an offset.
    app.set_raw_input(true);
    app.invoke_select(0);
    assert!(app.get_picture_open());
    app.set_as_shot(false);
    app.set_temperature(20.0);
    app.invoke_develop_changed();
    wait();
    assert_eq!(
        state.borrow().develop.edit.white_balance,
        WhiteBalance::Offset {
            mired: 20.0,
            tint: 0.0
        }
    );
    // A picture holding a kelvin light shows As shot at none, and
    // read back it is the light it was, not a step.
    let light = WhiteBalance::Custom {
        temperature: 3200.0,
        tint: 0.0,
    };
    let mut edit = state.borrow().develop.edit.clone();
    edit.white_balance = light.clone();
    crate::panel::edit::show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_as_shot());
    assert_eq!((app.get_temperature(), app.get_tint()), (0.0, 0.0));
    assert_eq!(read_edit(&app, &edit, None).white_balance, light);
    // Moved, it is an offset.
    app.set_as_shot(false);
    app.set_temperature(-15.0);
    assert_eq!(
        read_edit(&app, &edit, None).white_balance,
        WhiteBalance::Offset {
            mired: -15.0,
            tint: 0.0
        }
    );
}

/// A mask on a picture: its white is an offset from the picture's
/// global, Follow global not offered and on from the start; the
/// dropper under it stores the offset from the global's light.
#[test]
fn a_masks_white_on_a_picture_adds_to_the_global() {
    let app = window(2);
    let (state, _worker) = crate::testing::state_for(&app, picture_and_raw());
    let own = a_picture_up(&app, &state);
    {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            name: "Wall".into(),
            ..Default::default()
        });
        st.develop.target = Some(0);
    }
    app.set_panel_tab("Masks".into());
    app.set_target(1);
    // A warmer global, then the mask's white on.
    app.set_as_shot(false);
    app.set_temperature(30.0);
    app.set_tint(0.0);
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    assert!(app.get_local_wb_relative());
    assert_eq!(
        (app.get_local_temperature(), app.get_local_tint()),
        (0.0, 0.0)
    );
    assert_eq!(
        crate::testing::count_id(&app, "WhiteBalanceSection::follow-global-toggle"),
        0
    );
    // The mask's +20 is the picture's light moved by 50.
    app.set_local_temperature(20.0);
    let edit = read_edit(&app, &state.borrow().develop.edit, Some(0));
    let global = greycard_edit::white::picture_light(&edit.white_balance, own).unwrap();
    let mask = edit.adjustments[0].look.white_balance;
    let shift = crate::panel::color::local_white_shift(&mut state.borrow_mut(), (false, 30.0, 0.0))
        .expect("a picture's");
    assert_eq!(shift.global, global);
    let target = mask.temp_tint(global).unwrap();
    assert!((1e6 / own.cct - 1e6 / target.cct - 50.0).abs() < 1e-3);
    // The dropper under the mask: an offset from the global's, the
    // global left alone.
    white_from_neutral(state.borrow_mut(), &app, [0.4, 0.3, 0.2]).unwrap();
    assert!(app.get_local_wb_relative() && app.get_local_wb_on());
    assert!(app.get_local_temperature() < 0.0);
    assert_eq!(app.get_temperature(), 30.0);
}

fn a_lamp_mask(app: &App, state: &Rc<Shared>) -> greycard_core::TempTint {
    use greycard_core::color::profile_from_frame;
    app.invoke_select(0);
    let frame = daylight_frame();
    let profile = profile_from_frame(&frame).unwrap();
    let shot = resolve_white_balance(&frame, &profile, WhitePoint::AsShot).unwrap();
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(WhiteBase::from(&shot, 1.0));
        st.develop.frame = Some((Arc::new(frame), Box::new(profile)));
        st.develop.shown_turn = Some((0, current_turn(&st)));
        st.develop.edit.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            name: "Lamp".into(),
            ..Default::default()
        });
        st.develop.target = Some(0);
    }
    app.set_panel_tab("Masks".into());
    app.set_target(1);
    app.set_as_shot(true);
    shot.temp_tint
}

#[test]
fn a_masks_white_balance_starts_at_the_globals_and_takes_the_dropper() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let shot = a_lamp_mask(&app, &state);
    app.set_local_temperature(9000.0);
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    assert!(
        (app.get_local_temperature() as f64 - shot.cct).abs() < 1.0,
        "{} against {}",
        app.get_local_temperature(),
        shot.cct
    );
    assert!((app.get_local_tint() as f64 - shot.duv).abs() < 1e-4);
    // A custom global is taken as it stands, by a mask with no
    // light of its own, as a mask with none is shown.
    app.set_as_shot(false);
    app.set_temperature(4100.0);
    app.set_tint(0.003);
    crate::panel::edit::show_local_white(greycard_edit::LocalWhite::Off, &app);
    assert!(!app.get_local_wb_on() && !app.get_local_wb_kept());
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    assert_eq!(app.get_local_temperature(), 4100.0);
    assert_eq!(app.get_local_tint(), 0.003);
    let edit = read_edit(&app, &state.borrow().develop.edit, Some(0));
    assert_eq!(
        edit.adjustments[0].look.white_balance,
        greycard_edit::LocalWhite::Absolute {
            temperature: 4100.0,
            tint: 0.003f32 as f64
        }
    );
    // The dropper under a warm light, on the Masks tab: the mask's
    // white moves, the global's does not.
    app.set_local_wb_on(false);
    white_from_neutral(state.borrow_mut(), &app, [0.4, 0.3, 0.15]).unwrap();
    assert!(app.get_local_wb_on());
    assert!(
        app.get_local_temperature() < 4000.0,
        "{}",
        app.get_local_temperature()
    );
    assert_eq!(app.get_temperature(), 4100.0);
    assert_eq!(app.get_tint(), 0.003);
    // Off, the mask's light reaches nothing, and the global look
    // never carries one.
    app.set_local_wb_on(false);
    let edit = read_edit(&app, &state.borrow().develop.edit, Some(0));
    assert!(
        edit.adjustments[0]
            .look
            .white_balance
            .temp_tint(greycard_core::TempTint {
                cct: 5500.0,
                duv: 0.0
            })
            .is_none()
    );
    app.set_local_wb_on(true);
    let edit = read_edit(&app, &state.borrow().develop.edit, None);
    assert!(edit.look().white_balance.is_off());
}

/// A mask's white balance switched off keeps its light, and on
/// again brings it back rather than the global's, so the switch
/// compares the two; each switch is a step. A double-click on its
/// Temperature or Tint puts that slider alone back at the global's
/// white, a step, the switch left on; both back, the mask is the
/// global's.
#[test]
fn a_masks_white_balance_keeps_its_light_while_switched_off() {
    use greycard_edit::LocalWhite;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let shot = a_lamp_mask(&app, &state);
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
        slint::platform::update_timers_and_animations();
    };
    settle();
    let stored = || {
        state.borrow().sidecars[0].current().adjustments[0]
            .look
            .white_balance
    };
    let steps = || state.borrow().sidecars[0].history.len();
    let lamp = LocalWhite::Absolute {
        temperature: 3300.0,
        tint: -0.004f32 as f64,
    };
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    app.set_local_temperature(3300.0);
    app.set_local_tint(-0.004);
    app.invoke_view_changed();
    settle();
    assert_eq!(stored(), lamp);
    let before = steps();

    // Off: the light is kept, and the picture is the global's.
    app.set_local_wb_on(false);
    app.invoke_local_wb_toggled();
    settle();
    let LocalWhite::Absolute { temperature, tint } = lamp else {
        unreachable!()
    };
    assert_eq!(stored(), LocalWhite::Kept { temperature, tint });
    assert!(
        stored()
            .temp_tint(greycard_core::TempTint {
                cct: 5500.0,
                duv: 0.0
            })
            .is_none()
    );
    assert_eq!(steps(), before + 1, "switching off is a step");
    assert_eq!(app.get_local_temperature(), 3300.0);

    // On: the same light, not the global's.
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    settle();
    assert_eq!(stored(), lamp);
    assert_eq!(steps(), before + 2, "switching on is a step");

    // Through the sidecar's file and a fresh panel: off, then shown
    // again, the panel holds the kept light and brings it back.
    app.set_local_wb_on(false);
    app.invoke_local_wb_toggled();
    settle();
    let json = state.borrow().sidecars[0].to_json();
    let read = greycard_edit::Sidecar::from_json(&json, &greycard_edit::Edit::default()).unwrap();
    assert_eq!(
        read.current().adjustments[0].look.white_balance,
        LocalWhite::Kept { temperature, tint }
    );
    app.set_local_temperature(9000.0);
    app.set_local_wb_kept(false);
    {
        let mut st = state.borrow_mut();
        st.develop.edit = read.current().clone();
        crate::panel::edit::show_edit(&st, read.current(), &app, Some(0));
    }
    assert!(!app.get_local_wb_on());
    assert!(app.get_local_wb_kept());
    assert_eq!(app.get_local_temperature(), 3300.0);
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    assert_eq!(app.get_local_temperature(), 3300.0);
    assert_eq!(app.get_local_tint(), -0.004);
    settle();
    assert_eq!(stored(), lamp);

    // A double-click on Temperature: that slider alone back to the
    // global's white, As shot read as the kelvin it means; the
    // tint, the switch, and Follow global stay. One step.
    let before = steps();
    app.invoke_local_wb_slider_reset("temperature".into());
    settle();
    assert!(app.get_local_wb_on() && app.get_local_wb_kept());
    assert!(!app.get_local_wb_relative());
    assert!((app.get_local_temperature() as f64 - shot.cct).abs() < 1.0);
    assert_eq!(app.get_local_tint(), -0.004);
    assert_eq!(steps(), before + 1, "a reset is a step");
    // On Tint: the global's tint, the temperature left.
    let temperature = app.get_local_temperature();
    app.invoke_local_wb_slider_reset("tint".into());
    settle();
    assert_eq!(app.get_local_temperature(), temperature);
    assert!((app.get_local_tint() as f64 - shot.duv).abs() < 1e-4);
    assert!(app.get_local_wb_on());
    assert_eq!(steps(), before + 2, "a reset is a step");
    // Both back: the light under the mask is the global's, so the
    // mask's matrix on the picture is the one following the global
    // makes, none.
    let shift = crate::panel::color::local_white_shift(
        &mut state.borrow_mut(),
        (true, app.get_temperature(), app.get_tint()),
    )
    .expect("a raw's");
    let m = shift.local(&stored()).expect("a light");
    for (i, row) in m.iter().enumerate() {
        for (j, v) in row.iter().enumerate() {
            let identity = if i == j { 1.0 } else { 0.0 };
            assert!((v - identity).abs() < 1e-3, "{m:?}");
        }
    }
    // Switched off, the sliders take no hand: a reset reaching the
    // panel anyway leaves the kept light.
    app.set_local_temperature(3300.0);
    app.invoke_view_changed();
    app.set_local_wb_on(false);
    app.invoke_local_wb_toggled();
    settle();
    let before = (steps(), stored());
    app.invoke_local_wb_slider_reset("temperature".into());
    settle();
    assert!(!app.get_local_wb_on() && app.get_local_wb_kept());
    assert_eq!(app.get_local_temperature(), 3300.0);
    assert_eq!((steps(), stored()), before);
}

/// Follow global turns the mask's sliders into the offset from the
/// global's white and back, at the global as it stands, so nothing
/// moves; the dropper stores the light it finds less the global's;
/// a shown edit brings the switch back; and a double-click puts one
/// offset back to none.
#[test]
fn follow_global_turns_a_masks_light_into_an_offset_and_back() {
    use greycard_edit::LocalWhite;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    a_lamp_mask(&app, &state);
    app.set_as_shot(false);
    app.set_temperature(5000.0);
    app.set_tint(0.002);
    let global = greycard_core::TempTint {
        cct: 5000.0,
        duv: 0.002f32 as f64,
    };
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    app.set_local_temperature(3200.0);
    app.set_local_tint(-0.004);
    let stored = |app: &App| {
        read_edit(app, &state.borrow().develop.edit, Some(0)).adjustments[0]
            .look
            .white_balance
    };
    let light = stored(&app).temp_tint(global).unwrap();
    app.set_local_wb_relative(true);
    app.invoke_local_wb_relative_toggled();
    // 200 mired at 5000 K, 312.5 at 3200 K: 112.5 toward the
    // lower kelvin.
    assert_eq!(app.get_local_temperature(), -112.5);
    assert!((app.get_local_tint() + 0.006).abs() < 1e-6);
    let offset = stored(&app);
    assert!(matches!(offset, LocalWhite::Relative { .. }), "{offset:?}");
    let same = offset.temp_tint(global).unwrap();
    assert!((same.cct - light.cct).abs() < 1e-3 && (same.duv - light.duv).abs() < 1e-6);
    // The global moves; the light under the mask moves with it,
    // the same 112.5 mired warmer.
    let higher = greycard_core::TempTint {
        cct: 6000.0,
        duv: global.duv,
    };
    let moved = offset.temp_tint(higher).unwrap().cct;
    assert!(
        (moved - 1e6 / (1e6 / 6000.0 + 112.5)).abs() < 1e-6,
        "{moved}"
    );
    // The dropper: the light that makes the patch grey, stored as
    // that light less the global's.
    white_from_neutral(state.borrow_mut(), &app, [0.4, 0.3, 0.15]).unwrap();
    assert!(app.get_local_wb_relative());
    let picked_offset = stored(&app).temp_tint(global).unwrap();
    app.set_local_wb_relative(false);
    white_from_neutral(state.borrow_mut(), &app, [0.4, 0.3, 0.15]).unwrap();
    let picked = stored(&app).temp_tint(global).unwrap();
    assert!(matches!(stored(&app), LocalWhite::Absolute { .. }));
    assert!(
        (picked.cct - picked_offset.cct).abs() < 0.5,
        "{picked:?} {picked_offset:?}"
    );
    assert!((picked.duv - picked_offset.duv).abs() < 1e-5);
    // Back on, and off again: the light it was, to the slider's
    // own precision.
    app.set_local_temperature(3200.0);
    app.set_local_tint(-0.004);
    app.set_local_wb_relative(true);
    app.invoke_local_wb_relative_toggled();
    app.set_local_wb_relative(false);
    app.invoke_local_wb_relative_toggled();
    assert!((app.get_local_temperature() - 3200.0).abs() < 1e-2);
    assert!((app.get_local_tint() + 0.004).abs() < 1e-6);
    // A shown edit with an offset, kept while switched off, brings
    // the switch back with it.
    let mut edit = state.borrow().develop.edit.clone();
    edit.adjustments[0].look.white_balance = LocalWhite::KeptRelative {
        mired: 40.0,
        tint: 0.0,
    };
    crate::panel::edit::show_edit(&state.borrow(), &edit, &app, Some(0));
    assert!(app.get_local_wb_relative() && app.get_local_wb_kept());
    assert!(!app.get_local_wb_on());
    assert_eq!(app.get_local_temperature(), 40.0);
    // On, a double-click puts that offset alone back to none, the
    // other and Follow global left.
    app.set_local_wb_on(true);
    app.invoke_local_wb_toggled();
    app.set_local_tint(0.002);
    app.invoke_local_wb_slider_reset("temperature".into());
    assert!(app.get_local_wb_on() && app.get_local_wb_relative());
    assert_eq!(
        stored(&app),
        LocalWhite::Relative {
            mired: 0.0,
            tint: 0.002f32 as f64
        }
    );
    app.set_local_temperature(40.0);
    app.invoke_local_wb_slider_reset("tint".into());
    assert_eq!(
        stored(&app),
        LocalWhite::Relative {
            mired: 40.0,
            tint: 0.0
        }
    );
    app.invoke_local_wb_slider_reset("temperature".into());
    assert_eq!(
        stored(&app),
        LocalWhite::Relative {
            mired: 0.0,
            tint: 0.0
        }
    );
}

/// A window with a 6000 by 4000 picture on the viewport, centered,
/// at `zoom` (0 fits).
fn scrolled_view(zoom: f32) -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let app = window(1);
    let (state, worker) = crate::testing::retouch_state(&app);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
        st.develop.zoom = zoom;
    }
    (app, state, worker)
}

/// The tester's report: a drag that starts on the canvas round a
/// fitted picture pans nothing, a drag that starts on the picture
/// pans it as before, and one that starts there and leaves it
/// keeps panning. Zoomed in, the picture covers the view and a
/// drag anywhere pans.
#[test]
fn only_a_drag_that_starts_on_the_picture_pans_it() {
    let (app, state, _worker) = scrolled_view(0.0);
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let (vw, vh) = (app.get_view_width() as f32, app.get_view_height() as f32);
    let scale = app.window().scale_factor();
    let (mx, my) = (vw / scale / 2.0, vh / scale / 2.0);
    // Fitted, the picture in the middle and canvas in the corner.
    let canvas = (2.0, 2.0);
    assert!(!app.invoke_picture_at(canvas.0, canvas.1));
    assert!(app.invoke_picture_at(mx, my));
    let at = |p: (f32, f32)| (base.x + p.0, base.y + p.1);
    let drag_from = |p: (f32, f32), by: f32| {
        let (x, y) = at(p);
        crate::testing::drag(
            &app,
            &[(x, y), (x + 10.0, y + by / 4.0), (x + 40.0, y + by)],
        );
    };
    let still = state.borrow().develop.center;
    drag_from(canvas, 0.0);
    assert_eq!(state.borrow().develop.center, still, "the canvas panned it");
    // From the picture, out onto the canvas: it pans all the way.
    drag_from((mx, my), -(my - 2.0));
    let moved = state.borrow().develop.center;
    assert_ne!(moved, still, "the picture did not pan");
    assert!(
        moved.1 > still.1,
        "the pan followed the drag off the picture"
    );
    // Dragged clean off the view, every point counts as the
    // picture's, so a drag from anywhere brings it back.
    state.borrow_mut().develop.center = (36000.0, 2000.0);
    assert!(app.invoke_picture_at(canvas.0, canvas.1));
    drag_from(canvas, 0.0);
    assert!(
        state.borrow().develop.center.0 < 36000.0,
        "the stranded picture stayed off"
    );
    // Zoomed in, the canvas's old place is the picture's.
    state.borrow_mut().develop.zoom = 1.0;
    state.borrow_mut().develop.center = (3000.0, 2000.0);
    assert!(app.invoke_picture_at(canvas.0, canvas.1));
    drag_from(canvas, 0.0);
    assert_ne!(state.borrow().develop.center, (3000.0, 2000.0));
}

/// A wheel event at the middle of the view.
fn scroll(app: &App, delta_x: f32, delta_y: f32) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(600.0, 400.0),
            delta_x,
            delta_y,
        });
}

/// Under natural scrolling a swipe up arrives as a negative delta,
/// and the brush and the patch, values rather than content, turn it
/// back as a slider does: a swipe up grows them. The picture's zoom
/// keeps the system's way.
#[test]
fn under_natural_scrolling_the_brush_grows_with_a_swipe_up() {
    let (app, _state, _worker) = scrolled_view(1.0);
    app.global::<crate::SliderKeys>().set_natural(true);
    app.set_brush_size(0.05);
    app.set_placing("Brush".into());
    scroll(&app, 0.0, -60.0);
    assert!(
        (app.get_brush_size() - 0.055).abs() < 1e-6,
        "a swipe up grows the brush"
    );
    scroll(&app, 0.0, 60.0);
    assert!(
        (app.get_brush_size() - 0.05).abs() < 1e-6,
        "and a swipe down shrinks it"
    );
    app.set_placing("".into());
    app.set_patch_size(0.05);
    app.set_retouch_mode("Heal".into());
    scroll(&app, 0.0, -60.0);
    assert!((app.get_patch_size() - 0.055).abs() < 1e-6, "the patch too");
}

/// A mouse wheel's click, a single vertical delta of 60 px, zooms a
/// step about the pointer, from the fit as from a zoom.
#[test]
fn a_wheel_click_over_the_picture_zooms() {
    let (app, state, _worker) = scrolled_view(1.0);
    scroll(&app, 0.0, 60.0);
    assert_eq!(state.borrow().develop.zoom, 1.25);
    scroll(&app, 0.0, -60.0);
    assert_eq!(state.borrow().develop.zoom, 1.0);

    let (app, state, _worker) = scrolled_view(0.0);
    let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
    let fit = effective_zoom(&state.borrow(), vw, vh);
    scroll(&app, 0.0, 60.0);
    assert!((state.borrow().develop.zoom - fit * 1.25).abs() < 1e-6);
}

/// With the brush or the retouch patch in hand the wheel sizes it
/// by 1.1x for each 60 px of delta, however it arrives: a click is
/// one step, a touchpad's small deltas add up to one, and a turn of
/// direction starts the count over.
#[test]
fn the_wheel_sizes_the_brush_and_the_patch_by_the_accumulated_delta() {
    type Get = fn(&App) -> f32;
    type Put = fn(&App);
    let brush: (Get, Put) = (App::get_brush_size, |a| a.set_placing("Brush".into()));
    let patch: (Get, Put) = (App::get_patch_size, |a| a.set_retouch_mode("Heal".into()));
    for (size, hold) in [brush, patch] {
        let (app, _state, _worker) = scrolled_view(1.0);
        app.set_brush_size(0.05);
        app.set_patch_size(0.05);
        hold(&app);
        let base = size(&app);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-6;

        scroll(&app, 0.0, 60.0);
        assert!(near(size(&app), base * 1.1), "a click is a step");
        scroll(&app, 0.0, -60.0);
        assert!(near(size(&app), base), "and back");

        for _ in 0..6 {
            scroll(&app, 0.0, 10.0);
        }
        assert!(
            near(size(&app), base * 1.1),
            "six small deltas are one step"
        );
        for _ in 0..6 {
            scroll(&app, 0.0, -10.0);
        }
        assert!(near(size(&app), base), "and six back");

        for _ in 0..3 {
            scroll(&app, 0.0, 10.0);
        }
        for _ in 0..3 {
            scroll(&app, 0.0, -10.0);
        }
        assert!(near(size(&app), base), "a reversal does not step");
    }
}

/// A key held on the window's keys until the guard goes, a failed
/// assertion included: the window's modifiers must not outlive a test.
struct Held<'a>(&'a App, slint::platform::Key);

fn held(app: &App, key: slint::platform::Key) -> Held<'_> {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
    Held(app, key)
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let text: slint::SharedString = self.1.into();
        self.0
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    }
}

/// With the brush in hand Shift and the wheel feather it a twentieth
/// for each 60 px of delta, as Shift and a bracket do, held to the
/// slider's range: a touchpad's small deltas add up, a turn starts
/// the count over, a sideways delta (a Mac's Shift and wheel) counts
/// the same, natural scrolling is turned back, and the size stays.
/// The Masks tab's Feather slider shows each value at once.
#[test]
fn shift_and_the_wheel_feather_the_brush() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    app.set_brush_size(0.05);
    app.set_brush_feather(0.5);
    // A new mask, and the brush in it.
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Brush".into(), "Add".into());
    assert_eq!(app.get_placing(), "Brush");
    crate::testing::settle(&app);
    let feather = || app.get_brush_feather();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
    let slider = || {
        ElementHandle::find_by_element_id(&app, "AdjustmentsSection::brush-feather-slider")
            .next()
            .expect("the Feather slider is on screen")
            .accessible_value()
            .unwrap_or_default()
            .to_string()
    };
    let shift = held(&app, Key::Shift);

    scroll(&app, 0.0, 60.0);
    assert!(
        near(feather(), 0.55),
        "a click is a twentieth: {}",
        feather()
    );
    assert_eq!(slider(), "55%");
    scroll(&app, 0.0, -60.0);
    scroll(&app, 0.0, -60.0);
    assert!(near(feather(), 0.45), "and down: {}", feather());
    assert_eq!(slider(), "45%");

    for _ in 0..6 {
        scroll(&app, 0.0, 10.0);
    }
    assert!(near(feather(), 0.5), "six small deltas are one step");
    for _ in 0..3 {
        scroll(&app, 0.0, 10.0);
    }
    for _ in 0..3 {
        scroll(&app, 0.0, -10.0);
    }
    assert!(near(feather(), 0.5), "a reversal does not step");

    scroll(&app, 60.0, 0.0);
    assert!(near(feather(), 0.55), "a sideways click counts");
    for _ in 0..6 {
        scroll(&app, -10.0, 0.0);
    }
    assert!(near(feather(), 0.5), "and sideways small deltas");

    for _ in 0..12 {
        scroll(&app, 0.0, 60.0);
    }
    assert_eq!(feather(), 1.0, "held at the top");
    for _ in 0..24 {
        scroll(&app, 0.0, -60.0);
    }
    assert_eq!(feather(), 0.0, "held at the bottom");
    assert_eq!(slider(), "0%");

    // The window's own global, put back before the assertion.
    app.global::<crate::SliderKeys>().set_natural(true);
    scroll(&app, 0.0, -60.0);
    app.global::<crate::SliderKeys>().set_natural(false);
    assert!(
        near(feather(), 0.05),
        "a swipe up feathers under natural scrolling"
    );
    assert!(near(app.get_brush_size(), 0.05), "the size stays");

    // Shift let go, the wheel sizes the brush again and leaves the
    // feather.
    drop(shift);
    scroll(&app, 0.0, 60.0);
    assert!(near(app.get_brush_size(), 0.055), "the plain wheel sizes");
    assert!(near(feather(), 0.05), "and leaves the feather");
}

/// Ctrl with Shift still zooms with the brush in hand. With no brush
/// in hand Shift and the wheel do what the wheel alone does: a click
/// zooms and a sideways delta pans. The retouch patch, which Shift
/// and a bracket do not feather, keeps its sizing under Shift.
#[test]
fn shift_and_the_wheel_leave_the_rest_as_it_was() {
    use slint::platform::Key;
    let near = |a: f32, b: f32| (a - b).abs() < 1e-6;

    let (app, state, _worker) = scrolled_view(1.0);
    app.set_brush_size(0.05);
    app.set_placing("Brush".into());
    {
        let _ctrl = held(&app, Key::Control);
        let _shift = held(&app, Key::Shift);
        scroll(&app, 0.0, 60.0);
    }
    assert!(
        (state.borrow().develop.zoom - 1.25).abs() < 1e-4,
        "Ctrl zooms"
    );
    assert_eq!(app.get_brush_feather(), 0.5);
    assert!(near(app.get_brush_size(), 0.05));

    let (app, state, _worker) = scrolled_view(1.0);
    let scale = app.window().scale_factor();
    let _shift = held(&app, Key::Shift);
    scroll(&app, 0.0, 60.0);
    assert_eq!(state.borrow().develop.zoom, 1.25, "a click zooms");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1000));
    let center = state.borrow().develop.center;
    scroll(&app, 30.0, 0.0);
    assert_eq!(
        state.borrow().develop.center,
        (center.0 - 30.0 * scale / 1.25, center.1),
        "a sideways delta pans"
    );
    assert_eq!(app.get_brush_feather(), 0.5);

    let (app, _state, _worker) = scrolled_view(1.0);
    app.set_patch_size(0.05);
    let patch_feather = app.get_patch_feather();
    app.set_retouch_mode("Heal".into());
    let _shift = held(&app, Key::Shift);
    scroll(&app, 0.0, 60.0);
    assert!(near(app.get_patch_size(), 0.055), "the patch sizes");
    assert_eq!(app.get_patch_feather(), patch_feather);
    assert_eq!(app.get_brush_feather(), 0.5);
}

/// A touchpad's small deltas pan the picture with the fingers and
/// leave the zoom alone, adding up as they come; deltas on both
/// axes, or a tilted wheel's sideways click, pan too.
#[test]
fn a_touchpad_scroll_over_the_picture_pans() {
    let (app, state, _worker) = scrolled_view(1.0);
    let scale = app.window().scale_factor();
    scroll(&app, 0.0, 10.0);
    {
        let st = state.borrow();
        assert_eq!(st.develop.zoom, 1.0, "a small delta does not zoom");
        assert_eq!(st.develop.center, (3000.0, 2000.0 - 10.0 * scale));
    }
    for _ in 0..5 {
        scroll(&app, 3.0, -4.0);
    }
    {
        let st = state.borrow();
        assert_eq!(st.develop.zoom, 1.0);
        assert_eq!(
            st.develop.center,
            (3000.0 - 15.0 * scale, 2000.0 + 10.0 * scale)
        );
    }
    scroll(&app, 60.0, 60.0);
    assert_eq!(state.borrow().develop.zoom, 1.0);
    scroll(&app, 60.0, 0.0);
    assert_eq!(state.borrow().develop.zoom, 1.0);
    assert_eq!(state.borrow().develop.center.0, 3000.0 - 135.0 * scale);
}

/// A touchpad's fast flick carries deltas of a click's size and
/// more: one that is no whole number of clicks pans, and a whole
/// click within a quarter second of a pan is part of the pan. The
/// same click after a quiet spell is a wheel's, and zooms.
#[test]
fn a_flick_that_reaches_a_clicks_size_still_pans() {
    let (app, state, _worker) = scrolled_view(1.0);
    let scale = app.window().scale_factor();
    scroll(&app, 0.0, 72.0);
    {
        let st = state.borrow();
        assert_eq!(st.develop.zoom, 1.0, "72 px is no whole click");
        assert_eq!(st.develop.center.1, 2000.0 - 72.0 * scale);
    }
    // Well after that: a flick's ramp, which lands on a whole click
    // on its way up.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1000));
    for dy in [8.0, 24.0, 48.0, 60.0] {
        scroll(&app, 0.0, dy);
    }
    {
        let st = state.borrow();
        assert_eq!(st.develop.zoom, 1.0, "a click's size mid-pan pans");
        assert_eq!(st.develop.center.1, 2000.0 - 212.0 * scale);
    }
    // Still within the quarter second of the last pan.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
    scroll(&app, 0.0, -120.0);
    assert_eq!(state.borrow().develop.zoom, 1.0);
    // A quiet spell, and the same click zooms.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
    scroll(&app, 0.0, 60.0);
    assert_eq!(state.borrow().develop.zoom, 1.25);
}

/// A high-resolution wheel's fragments pan a little, and its whole
/// detent, close behind them, still zooms: fragments that small
/// are no flick.
#[test]
fn a_high_resolution_wheels_detent_still_zooms() {
    let (app, state, _worker) = scrolled_view(1.0);
    let scale = app.window().scale_factor();
    for _ in 0..3 {
        scroll(&app, 0.0, 15.0);
    }
    assert_eq!(state.borrow().develop.zoom, 1.0);
    assert_eq!(state.borrow().develop.center.1, 2000.0 - 45.0 * scale);
    scroll(&app, 0.0, 60.0);
    assert_eq!(state.borrow().develop.zoom, 1.25);
}

/// A zoom by nothing (Ctrl and a purely sideways scroll; a gesture
/// that only rotates) leaves a fitted picture fitted.
#[test]
fn a_zoom_by_nothing_keeps_the_fit() {
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker) = scrolled_view(0.0);
    app.invoke_zoom(1.0, 600.0, 400.0);
    assert_eq!(state.borrow().develop.zoom, 0.0);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    scroll(&app, 60.0, 0.0);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    let st = state.borrow();
    assert_eq!(st.develop.zoom, 0.0, "still the fit");
    assert_eq!(st.develop.center, (3000.0, 2000.0));
}

/// Where the whole picture is in view a pan has nowhere to go: the
/// picture stays put, and nothing zooms instead.
#[test]
fn a_touchpad_scroll_on_a_fitted_picture_does_nothing() {
    let (app, state, _worker) = scrolled_view(0.0);
    for _ in 0..10 {
        scroll(&app, 7.0, -12.0);
    }
    let st = state.borrow();
    assert_eq!(st.develop.zoom, 0.0);
    assert_eq!(st.develop.center, (3000.0, 2000.0));
}

/// With Ctrl held a touchpad's delta zooms, by as much of a step as
/// the delta is of a click, and does not pan.
#[test]
fn ctrl_and_a_touchpad_scroll_zooms() {
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker) = scrolled_view(1.0);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    scroll(&app, 0.0, 10.0);
    let zoomed = state.borrow().develop.zoom;
    assert!(
        (zoomed - 1.25f32.powf(10.0 / 60.0)).abs() < 1e-5,
        "zoomed to {zoomed}"
    );
    // Six of them make a click's step.
    for _ in 0..5 {
        scroll(&app, 0.0, 10.0);
    }
    assert!((state.borrow().develop.zoom - 1.25).abs() < 1e-4);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    // Let go of Ctrl and the same delta pans again.
    let before = state.borrow().develop.center;
    scroll(&app, 0.0, 10.0);
    assert!((state.borrow().develop.zoom - 1.25).abs() < 1e-4);
    assert_ne!(state.borrow().develop.center, before);
}

/// The module strip's Library and Develop icons: the grid and the
/// one frame, the one on screen checked; G agrees with them; from the
/// lightbox, each its own way out.
#[test]
fn library_and_loupe_switch_the_view_and_the_one_on_screen_is_pressed() {
    use crate::testing::{click_workspace_tab, workspace_tab_on};
    let app = window(6);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(6));
    app.invoke_select(0);
    assert!(!app.get_grid_open());
    assert_eq!(workspace_tab_on(&app, "develop"), Some(true));
    assert_eq!(workspace_tab_on(&app, "library"), Some(false));
    let library_at = crate::testing::workspace_tab(&app, "library")
        .expect("library tab")
        .absolute_position();
    // In the left module strip, near the top.
    assert!(library_at.x < 48.0 && library_at.y < 60.0, "{library_at:?}");
    click_workspace_tab(&app, "library");
    assert!(app.get_grid_open());
    assert_eq!(workspace_tab_on(&app, "library"), Some(true));
    assert_eq!(workspace_tab_on(&app, "develop"), Some(false));
    // Where it was in Develop.
    let there = crate::testing::workspace_tab(&app, "library")
        .expect("library tab")
        .absolute_position();
    assert_eq!((there.x, there.y), (library_at.x, library_at.y));
    // Library again is still the library; G agrees with the two.
    click_workspace_tab(&app, "library");
    assert!(app.get_grid_open());
    click_workspace_tab(&app, "develop");
    assert!(!app.get_grid_open());
    crate::testing::press(&app, "g");
    assert!(app.get_grid_open());
    assert_eq!(workspace_tab_on(&app, "library"), Some(true));
    // The lightbox has the whole window, the strips away: Ctrl+2
    // leaves it for the frame in Develop. It is one of Library's
    // views, so Ctrl+1 keeps it.
    app.invoke_lightbox_enter();
    assert!(app.get_lightbox());
    assert_eq!(app.get_edge_l(), 0.0, "no strip in the lightbox");
    crate::testing::press_ctrl(&app, "2");
    assert!(!app.get_lightbox(), "Ctrl+2");
    assert!(!app.get_grid_open(), "Ctrl+2");
    app.invoke_lightbox_enter();
    crate::testing::press_ctrl(&app, "1");
    assert!(app.get_lightbox(), "Ctrl+1");
    app.invoke_lightbox_leave();
    // And between the two, outside it.
    crate::testing::press_ctrl(&app, "2");
    assert!(!app.get_grid_open());
    assert_eq!(app.get_workspace(), "develop");
    crate::testing::press_ctrl(&app, "1");
    assert!(app.get_grid_open());
    assert_eq!(app.get_workspace(), "library");
}

/// The Help menu's two of its own: the keys sheet, and the guide,
/// which a test never opens a browser for.
#[test]
fn help_has_the_keys_and_the_guide_and_a_test_opens_no_browser() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    assert_eq!(crate::testing::count_id(&app, "TopBar::help"), 1);
    app.invoke_guide_asked();
    assert_eq!(app.get_status(), "the guide is open in the browser");
    assert_eq!(Shown::sheet("keys"), Ok(Shown::Keys));
    assert_eq!(Shown::sheet("help"), Ok(Shown::Help));
    assert_eq!(Shown::sheet("export-menu"), Ok(Shown::ExportMenu));
    Shown::Keys.open(&app);
    assert!(app.get_keys_open());
    assert!(app.get_keys_rows().row_count() > 20);
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(!app.get_keys_open());
    // The menu asked for opens it, and the ask is spent.
    slint::platform::update_timers_and_animations();
    Shown::Help.open(&app);
    crate::testing::count_id(&app, "TopBar::help");
    slint::platform::update_timers_and_animations();
    assert!(!app.get_help_menu_shown());
}

#[test]
fn the_navigators_zooms_fit_fill_and_choose_a_level() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.set_left_hidden(false);
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    crate::testing::settle(&app);
    let zoom = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        effective_zoom(&state.borrow(), vw, vh)
    };
    let mode = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        zoom_mode(&state.borrow(), vw, vh).0
    };
    let fitted = zoom();
    assert!(fitted < 1.0, "{fitted}");
    assert_eq!(mode(), "fit");
    crate::testing::click_id(&app, "NavigatorSection::one-button");
    assert_eq!(zoom(), 1.0);
    assert_eq!(mode(), "100");
    // Clicking the chevron beside FIT opens its menu, and the first entry
    // is Fit, the second Fill.
    app.set_zoom_menu_shown(false);
    let chevrons = || {
        let mut all: Vec<_> = i_slint_backend_testing::ElementHandle::find_by_element_id(
            &app,
            "NavChoice::chevron-box",
        )
        .collect();
        all.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
        all
    };
    let click_chevron = |i: usize| {
        let c = &chevrons()[i];
        let (at, size) = (c.absolute_position(), c.size());
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    };
    click_chevron(0);
    crate::testing::press(&app, slint::platform::Key::DownArrow);
    crate::testing::press(&app, slint::platform::Key::DownArrow);
    crate::testing::press(&app, slint::platform::Key::Return);
    slint::platform::update_timers_and_animations();
    let filled = zoom();
    let (vw, vh) = (app.get_view_width() as f32, app.get_view_height() as f32);
    assert!(filled > fitted, "{filled} over {fitted}");
    assert!(6000.0 * filled >= vw - 1.0 && 4000.0 * filled >= vh - 1.0);
    assert_eq!(mode(), "fill");
    // Clicking the chevron beside the user zoom opens its menu: 50% is
    // the fifth entry, 6% being the first.
    click_chevron(1);
    for _ in 0..5 {
        crate::testing::press(&app, slint::platform::Key::DownArrow);
    }
    crate::testing::press(&app, slint::platform::Key::Return);
    slint::platform::update_timers_and_animations();
    assert_eq!(zoom(), 0.5);
    assert_eq!(mode(), "custom");
    // Update the Navigator's custom zoom manually since no render frame runs in this test.
    app.invoke_zoom_to(2.0, 100.0, 100.0);
    let shown_mode = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        show_zoom_mode(&state.borrow(), &app, vw, vh);
        crate::testing::settle(&app);
    };
    shown_mode();
    assert_eq!(app.get_zoom_mode(), "custom");
    assert_eq!(
        crate::testing::label_of(&app, "NavigatorSection::levels-button"),
        "200%"
    );
    // Clicking the text of FILL goes directly to FILL, and clicking the text
    // of the user zoom (200%) goes directly back to 200%.
    let click_word = |id: &str| {
        let e = i_slint_backend_testing::ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("{id}"));
        let (at, size) = (e.absolute_position(), e.size());
        crate::testing::click(&app, at.x + 8.0, at.y + size.height / 2.0);
    };
    click_word("NavigatorSection::fit-button");
    crate::testing::settle(&app);
    assert_eq!(mode(), "fill");
    click_word("NavigatorSection::levels-button");
    crate::testing::settle(&app);
    assert_eq!(zoom(), 2.0);
    assert_eq!(mode(), "custom");
    // Back to FILL by its text, then a click on the frame zooms to
    // the click's level there (50% from the list, not the hand's
    // 200%), and a double-click goes back.
    click_word("NavigatorSection::fit-button");
    crate::testing::settle(&app);
    assert_eq!(mode(), "fill");
    shown_mode();
    // The Navigator's picture, as a develop would send it.
    app.set_navigator(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
        slint::Rgba8Pixel,
    >::new(60, 40)));
    crate::testing::settle(&app);
    let shown = crate::testing::all_by_id(&app, "NavigatorSection::shown")
        .into_iter()
        .next()
        .expect("the Navigator's frame");
    let (p, z) = (shown.absolute_position(), shown.size());
    let position = slint::LogicalPosition::new(p.x + z.width / 4.0, p.y + z.height / 4.0);
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    app.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    app.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    // The level picked from the list (50%), not the hand's 200%.
    assert_eq!(zoom(), 0.5, "the click's zoom");
    let c = state.borrow().develop.center;
    assert!(c.0 < 3000.0 && c.1 < 2000.0, "toward the click: {c:?}");
    // Check the reported mode without advancing time so the next press
    // acts as a double-click that pans rather than resetting to fit.
    let shown = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        show_zoom_mode(&state.borrow(), &app, vw, vh);
    };
    shown();
    let press = |position| {
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    let further = slint::LogicalPosition::new(p.x + z.width * 0.75, p.y + z.height * 0.75);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: further });
    press(further);
    assert_eq!(zoom(), 0.5, "still zoomed");
    let moved = state.borrow().develop.center;
    assert!(moved.0 > c.0 && moved.1 > c.1, "moved there: {moved:?}");
    // A double-click made while zoomed goes back.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
    shown();
    press(further);
    press(further);
    crate::testing::settle(&app);
    assert_eq!(mode(), "fill", "the double-click back");
    // Verify the snapshot flag opens the levels menu, Escape dismisses it,
    // and Space still triggers 1:1 zoom on the main window.
    let found = |title: &str| {
        crate::testing::menu_entries(&app)
            .into_iter()
            .filter(|e| e.accessible_label().as_deref() == Some(title))
            .count()
    };
    assert_eq!(found("1600%"), 0, "no menu yet");
    app.set_zoom_menu_shown(true);
    assert_eq!(found("1600%"), 1, "the menu is up");
    crate::testing::press(&app, slint::platform::Key::Escape);
    slint::platform::update_timers_and_animations();
    assert_eq!(found("1600%"), 0, "the menu is away");
    crate::testing::press(&app, " ");
    assert_eq!(zoom(), 1.0);
    assert_eq!(Shown::sheet("zoom"), Ok(Shown::Zoom));
}

#[test]
fn a_zoom_glides_to_its_level_and_a_wheel_takes_over() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    crate::testing::settle(&app);
    GLIDES.with(|g| g.set(true));
    let fitted = view_now(&state.borrow(), &app);
    let (mx, my) = (
        app.get_view_width() as f32 / 2.0 / app.window().scale_factor() + 100.0,
        app.get_view_height() as f32 / 2.0 / app.window().scale_factor(),
    );
    app.invoke_zoom_to(1.0, mx, my);
    let started = {
        let st = state.borrow();
        let glide = st.develop.zoom_glide.expect("gliding");
        assert_eq!((glide.from, glide.asked), (fitted, 1.0));
        assert_eq!(view_now(&st, &app), fitted, "it starts where the view was");
        glide.started
    };
    // A step part way: between the two, the clicked point held.
    glide_step_at(
        &mut state.borrow_mut(),
        &app,
        started + std::time::Duration::from_millis(60),
    );
    let (z, c) = view_now(&state.borrow(), &app);
    assert!(z > fitted.0 && z < 1.0, "{z}");
    let scale = app.window().scale_factor();
    let off = 100.0 * scale;
    let clicked = fitted.1.0 + off / fitted.0;
    assert!(((clicked - c.0) * z - off).abs() < 0.5, "the point held");
    // Done: the level asked for.
    glide_step_at(&mut state.borrow_mut(), &app, started + zoom::GLIDE);
    {
        let st = state.borrow();
        assert!(st.develop.zoom_glide.is_none());
        assert_eq!(st.develop.zoom, 1.0);
    }
    // Back to fit, and a wheel part way: the glide ends where the wheel
    // left it, fit not forced after.
    app.invoke_reset_view();
    let started = state.borrow().develop.zoom_glide.expect("gliding").started;
    state.borrow_mut().develop.zoom *= 1.1;
    let wheeled = state.borrow().develop.zoom;
    glide_step_at(&mut state.borrow_mut(), &app, started + zoom::GLIDE);
    assert!(state.borrow().develop.zoom_glide.is_none());
    assert_eq!(state.borrow().develop.zoom, wheeled);
    GLIDES.with(|g| g.set(false));
}

#[test]
fn a_navigator_press_during_a_glide_aims_it_and_does_not_end_it() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    crate::testing::settle(&app);
    // Where the click lands without a glide.
    app.invoke_zoom_at(0.25, 0.25, 1.0);
    let landed = state.borrow().develop.center;
    app.invoke_reset_view();
    state.borrow_mut().develop.center = (3000.0, 2000.0);
    crate::testing::settle(&app);
    GLIDES.with(|g| g.set(true));
    app.invoke_zoom_at(0.25, 0.25, 1.0);
    let started = state.borrow().develop.zoom_glide.expect("gliding").started;
    glide_step_at(
        &mut state.borrow_mut(),
        &app,
        started + std::time::Duration::from_millis(30),
    );
    assert!(state.borrow().develop.zoom < 1.0, "part way");
    app.invoke_navigate(0.25, 0.25);
    let retargeted = state
        .borrow()
        .develop
        .zoom_glide
        .expect("still gliding")
        .started;
    glide_step_at(&mut state.borrow_mut(), &app, retargeted + zoom::GLIDE);
    GLIDES.with(|g| g.set(false));
    let st = state.borrow();
    assert!(st.develop.zoom_glide.is_none());
    assert_eq!(st.develop.zoom, 1.0);
    let c = st.develop.center;
    assert!(
        (c.0 - landed.0).abs() < 0.5 && (c.1 - landed.1).abs() < 0.5,
        "{c:?} against {landed:?}"
    );
}

#[test]
fn a_glide_to_fit_reads_as_fit_all_the_way() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    crate::testing::settle(&app);
    app.invoke_zoom_at(0.5, 0.5, 0.5);
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    assert_eq!(zoom_mode(&state.borrow(), vw, vh), ("custom", 0.5));
    GLIDES.with(|g| g.set(true));
    app.invoke_reset_view();
    let started = state.borrow().develop.zoom_glide.expect("gliding").started;
    glide_step_at(
        &mut state.borrow_mut(),
        &app,
        started + std::time::Duration::from_millis(30),
    );
    let (gliding, part_way, read) = {
        let st = state.borrow();
        (
            st.develop.zoom_glide,
            st.develop.zoom,
            zoom_mode(&st, vw, vh),
        )
    };
    GLIDES.with(|g| g.set(false));
    let glide = gliding.expect("still gliding");
    assert!(part_way > glide.to.0 && part_way < 0.5, "part way");
    assert_eq!(read, ("fit", glide.to.0));
}

/// The panels' hide buttons and the undo and redo buttons show a
/// picture and no text: each says its word at the pointer after a
/// rest, the word names what a press will do, and the press takes it
/// down.
#[test]
fn the_hide_buttons_and_undo_say_their_words_after_a_rest() {
    use crate::testing::rest_on_id;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    app.set_can_undo(true);
    app.set_can_redo(true);
    let away = || {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(2.0, 2.0),
            });
        slint::platform::update_timers_and_animations();
    };
    // Each by its id, and the word it says, in the window's language.
    for (label, words) in [
        ("PanelHead::undo-button", "Undo"),
        ("PanelHead::redo-button", "Redo"),
        ("App::left-collapse", "Hide panel"),
        ("StripBar::strip-collapse", "Hide filmstrip"),
    ] {
        assert_eq!(app.get_tip_text(), "", "no word before a rest on {label}");
        rest_on_id(&app, label);
        assert_eq!(app.get_tip_text(), crate::i18n::text(words), "{label}");
        away();
        assert_eq!(app.get_tip_text(), "", "{label} leaves with the pointer");
    }
    // The panel scrolled under a resting pointer takes the word
    // down; the Develop tab is long enough to scroll.
    app.set_panel_tab("Develop".into());
    crate::testing::rest_on_id(&app, "PanelHead::undo-button");
    assert_eq!(app.get_tip_text(), "Undo");
    app.set_panel_scroll(-40.0);
    assert_ne!(app.get_panel_scroll(), 0.0, "the panel scrolls");
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_tip_text(), "", "a scroll took the word down");
    away();
    // A key takes the word down, and a panel the key puts away
    // takes its controls with it: F8 over a resting Undo.
    away();
    crate::testing::rest_on_id(&app, "PanelHead::undo-button");
    assert_eq!(app.get_tip_text(), "Undo");
    crate::testing::press(&app, slint::platform::Key::F8);
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_tip_text(), "", "a key took the word down");
    crate::testing::press(&app, slint::platform::Key::F8);
    away();
    // The press: the word, then the panel gone and the word with it,
    // and the handle left at the edge says the way back.
    let (x, y) = crate::testing::rest_on_id(&app, "App::left-collapse");
    assert_eq!(app.get_tip_text(), "Hide panel");
    click(&app, x, y);
    assert_eq!(app.get_tip_text(), "", "the press took the word down");
    assert!(app.get_left_hidden());
    away();
    crate::testing::rest_on_id(&app, "App::left-handle");
    assert_eq!(app.get_tip_text(), "Show panel");
}

#[test]
fn fill_sticks_across_frames_zoom_toggles_resize_and_crop() {
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.set_left_hidden(false);
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    crate::testing::settle(&app);

    let zoom = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        effective_zoom(&state.borrow(), vw, vh)
    };
    let mode = || {
        let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
        zoom_mode(&state.borrow(), vw, vh).0
    };

    // Choose Fill: zoom stays 0 (default mode) with fill enabled.
    let fit_landscape = zoom();
    app.invoke_zoom_fill();
    assert_eq!(state.borrow().develop.zoom, 0.0);
    assert!(state.borrow().develop.fill);
    assert_eq!(app.get_fit_pref(), "fill");
    assert_eq!(mode(), "fill");
    assert_eq!(zoom_label(0.0, fills(&state.borrow())), "Fill");
    let fill_landscape = zoom();
    assert!(fill_landscape > fit_landscape);

    // Switching to a portrait photo keeps Fill and recalculates it for the new orientation.
    app.invoke_select(1);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (4000, 6000);
        st.develop.center = (2000.0, 3000.0);
    }
    assert_eq!(mode(), "fill");
    let fill_portrait = zoom();
    let (vw, vh) = (app.get_view_width() as f32, app.get_view_height() as f32);
    assert!(4000.0 * fill_portrait >= vw - 1.0 && 6000.0 * fill_portrait >= vh - 1.0);
    assert!((fill_portrait - fill_landscape).abs() > 1e-3);

    // Resizing the window recalculates Fill dynamically.
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 950.0));
    crate::testing::settle(&app);
    let fill_narrow = zoom();
    assert!(fill_narrow < fill_portrait);
    assert_eq!(mode(), "fill");

    // Clicking the image zooms to the click's level, and clicking again returns to Fill.
    app.set_click_zoom(2.0);
    let scale = app.window().scale_factor();
    let (cx, cy) = (
        app.get_view_width() as f32 / 2.0 / scale,
        app.get_view_height() as f32 / 2.0 / scale,
    );
    app.invoke_toggle_zoom(cx, cy);
    assert_eq!(zoom(), 2.0);
    assert_eq!(mode(), "custom");
    app.invoke_toggle_zoom(cx, cy);
    assert_eq!(state.borrow().develop.zoom, 0.0);
    assert_eq!(mode(), "fill");

    // Space (100%) and Z (300%) toggle back to Fill.
    app.invoke_zoom_key(1.0);
    assert_eq!(zoom(), 1.0);
    assert_eq!(mode(), "100");
    app.invoke_zoom_key(1.0);
    assert_eq!(mode(), "fill");

    app.invoke_zoom_key(3.0);
    assert_eq!(zoom(), 3.0);
    app.invoke_zoom_key(3.0);
    assert_eq!(mode(), "fill");

    // Middle-click (200%) toggles back to Fill.
    app.invoke_toggle_zoom_200(cx, cy);
    assert_eq!(zoom(), 2.0);
    app.invoke_toggle_zoom_200(cx, cy);
    assert_eq!(mode(), "fill");

    // Crop mode temporarily uses Fit, and leaving Crop mode returns to Fill.
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
    assert_eq!(mode(), "fit");
    app.set_crop_mode(false);
    app.invoke_crop_toggled();
    assert_eq!(mode(), "fill");

    // Switching back to Fit clears Fill preference.
    app.invoke_reset_view();
    assert!(!state.borrow().develop.fill);
    assert_eq!(app.get_fit_pref(), "fit");
    assert_eq!(mode(), "fit");
}

/// NAVIGATOR is one height, its header and a box the width inside
/// the section's box at 3:2, with a 3:2 frame, a 16:9 one, a portrait one, and a
/// chosen frame whose picture is on its way: nothing below it
/// moves. The frame sits centered in the box at its own shape,
/// and a press on it navigates by where it fell on the frame, not
/// on the box, or on the crop's part of it while cropping. On the
/// empty box a press navigates nowhere. With nothing chosen, the
/// header and its zooms alone.
#[test]
fn the_navigator_keeps_one_height_whatever_the_frame() {
    use crate::testing::{click, settle};
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let asked = Rc::new(Cell::new((-1.0f32, -1.0f32)));
    let a = asked.clone();
    app.on_navigate(move |x, y| a.set((x, y)));
    let picture = |w: u32, h: u32| {
        slint::Image::from_rgba8(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h))
    };
    let find = |id: &str| {
        let e = ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("{id} in the window"));
        (e.absolute_position(), e.size())
    };
    // A body's growth is the section's 120ms fold.
    let show = |image: slint::Image| {
        app.set_navigator(image);
        settle(&app);
        settle(&app);
    };
    app.set_selected(0);
    let mut heights = Vec::new();
    // Zoomed, so a press moves the view (at fit it zooms there).
    app.set_zoom_mode("custom".into());
    for (w, h) in [(300, 200), (320, 180), (200, 300)] {
        show(picture(w, h));
        let (section_at, section) = find("App::navigator-section");
        heights.push(section.height);
        let (held_at, held) = find("NavigatorSection::held");
        assert!(
            (held.height - held.width / 1.5).abs() < 0.5,
            "the box at 3:2: {held:?}"
        );
        // Inside the section's body: 8 px of padding under it.
        assert!(
            held_at.y > section_at.y
                && (held_at.y + held.height + 8.0 - section_at.y - section.height).abs() < 0.5,
            "the header, then the box: {held_at:?} {held:?} in {section_at:?} {section:?}"
        );
        let (at, shown) = find("NavigatorSection::shown");
        let shape = w as f32 / h as f32;
        assert!(
            (shown.width / shown.height - shape).abs() < 0.02,
            "{shown:?} at {shape}"
        );
        assert!(
            (at.x + shown.width / 2.0 - held_at.x - held.width / 2.0).abs() < 1.0
                && (at.y + shown.height / 2.0 - held_at.y - held.height / 2.0).abs() < 1.0,
            "centered: {at:?} {shown:?} in {held_at:?} {held:?}"
        );
        // A press a quarter in from the frame's left and top.
        asked.set((-1.0, -1.0));
        click(&app, at.x + shown.width / 4.0, at.y + shown.height / 4.0);
        let (x, y) = asked.get();
        assert!(
            (x - 0.25).abs() < 0.02 && (y - 0.25).abs() < 0.02,
            "{x} {y} at {w}x{h}"
        );
    }
    // Cropping, the crop's part shown (the right half): a press at
    // its middle is three quarters across the frame, not halfway.
    show(picture(300, 200));
    app.set_nav_crop_x(0.5);
    app.set_nav_crop_y(0.0);
    app.set_nav_crop_w(0.5);
    app.set_nav_crop_h(1.0);
    app.set_crop_mode(true);
    settle(&app);
    let (at, shown) = find("NavigatorSection::shown");
    assert!(
        (shown.width / shown.height - 0.75).abs() < 0.02,
        "the crop's shape: {shown:?}"
    );
    asked.set((-1.0, -1.0));
    click(&app, at.x + shown.width / 2.0, at.y + shown.height / 2.0);
    let (x, y) = asked.get();
    assert!(
        (x - 0.75).abs() < 0.02 && (y - 0.5).abs() < 0.02,
        "{x} {y} through the crop"
    );
    app.set_crop_mode(false);
    settle(&app);
    // Chosen, its picture on its way: the box holds its place and
    // a press on it navigates nowhere.
    show(slint::Image::default());
    heights.push(find("App::navigator-section").1.height);
    let (held_at, held) = find("NavigatorSection::held");
    asked.set((-1.0, -1.0));
    click(
        &app,
        held_at.x + held.width / 2.0,
        held_at.y + held.height / 2.0,
    );
    assert_eq!(asked.get(), (-1.0, -1.0), "no frame, no navigating");
    assert!(
        heights.iter().all(|h| (h - heights[0]).abs() < 0.5),
        "{heights:?}"
    );
    // Nothing chosen: the header alone, as before.
    app.set_selected(-1);
    settle(&app);
    settle(&app);
    assert!(
        ElementHandle::find_by_element_id(&app, "NavigatorSection::held")
            .next()
            .is_none(),
        "no box with nothing chosen"
    );
    let header = find("App::navigator-section").1.height;
    assert!(
        header > 0.0 && header < heights[0] - held.height + 1.0,
        "the header alone: {header} against {heights:?}"
    );
}

/// At a wide pane NAVIGATOR keeps the pane's width but stops
/// growing taller: a panorama takes the whole width, and a
/// portrait the capped height, the section one height for both.
#[test]
fn the_navigator_grows_no_taller_at_a_wide_pane() {
    use crate::testing::settle;
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    app.set_left_size(500.0);
    app.set_selected(0);
    let find = |id: &str| {
        let e = ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("{id} in the window"));
        (e.absolute_position(), e.size())
    };
    let show = |w: u32, h: u32| {
        app.set_navigator(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
            slint::Rgba8Pixel,
        >::new(w, h)));
        settle(&app);
        settle(&app);
    };
    // The cap: a 3:2 box 300 px wide.
    let tallest = 300.0 / 1.5;
    show(1000, 200);
    let section = find("App::navigator-section").1;
    let (_, held) = find("NavigatorSection::held");
    let (_, shown) = find("NavigatorSection::shown");
    // The section's body, less its 6 px sides.
    assert!(
        held.width > 400.0 && (held.width + 12.0 - section.width).abs() < 0.5,
        "the box the pane's width: {held:?} in {section:?}"
    );
    assert!((held.height - tallest).abs() < 0.5, "capped: {held:?}");
    assert!(
        (shown.width - held.width).abs() < 0.5 && (shown.height - held.width / 5.0).abs() < 0.5,
        "the panorama across the whole width: {shown:?} in {held:?}"
    );
    show(200, 300);
    let (_, portrait) = find("NavigatorSection::held");
    let (_, shown) = find("NavigatorSection::shown");
    assert!(
        (portrait.height - tallest).abs() < 0.5,
        "the portrait's box no taller: {portrait:?}"
    );
    assert!(
        (shown.height - tallest).abs() < 0.5 && (shown.width - tallest * 2.0 / 3.0).abs() < 0.5,
        "the portrait at the capped height: {shown:?}"
    );
    assert!(
        (find("App::navigator-section").1.height - section.height).abs() < 0.5,
        "one height for both"
    );
}

/// 100% is one picture pixel a physical pixel at any UI scale: at a
/// scale of 1.5 the view is 1.5 physical pixels a logical one, the
/// zoom the viewport draws at 100% is 1, and that is not past 1:1,
/// so the picture is read as it always was; at 200% it is past, and
/// each picture pixel is a block (`magnify`).
///
/// What it pins is the window's half: the size the renderer draws at
/// (`view-width`, which the render hands `Renderer::render`) is the
/// view's physical pixels, not its logical ones, and the zoom the menu
/// names goes to the renderer as it is, not times the scale. Were
/// either logical, 100% at 1.5 would draw at 1.5 target pixels a
/// picture pixel and come out blocks. The renderer's half, strictly
/// past one target pixel a picture pixel, is `magnify`'s and the
/// viewport crate's tests'.
#[test]
fn a_one_and_a_half_ui_scale_at_100_is_not_past_1_to_1() {
    use greycard_viewport::render::magnify::magnified;
    let (app, state, _worker) = hover_frame(1.5);
    assert_eq!(app.window().scale_factor(), 1.5);
    let view = i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "App::view")
        .next()
        .expect("the viewport is on screen")
        .size();
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    assert!(
        (vw as f32 - view.width * 1.5).abs() <= 1.0,
        "the view is {vw} physical pixels for {} logical",
        view.width
    );
    let (mx, my) = view_middle(&app);
    let drawn_at = |level: f32| {
        app.invoke_zoom_to(level, mx, my);
        let st = state.borrow();
        assert_eq!(st.develop.zoom, level);
        effective_zoom(&st, vw, vh)
    };
    let at_100 = drawn_at(1.0);
    assert_eq!(at_100, 1.0);
    assert!(!magnified(at_100, 1.0), "100% at a scale of 1.5");
    let at_200 = drawn_at(2.0);
    assert_eq!(at_200, 2.0);
    assert!(magnified(at_200, 1.0), "200% at a scale of 1.5");
}

/// The source pixel under a point of the leveled plane, in f64 and
/// written from the geometry's own description rather than its code:
/// the stretch and the shear about the plane's center, the keystone at
/// its strength, then the fine turn, the quarter turns, and the
/// mirror, about the source's center; then the desqueezed long side
/// back to the source's.
fn plane_to_source(g: &Geometry, (sw, sh): (f64, f64), r: (f64, f64)) -> (f64, f64) {
    let by = f64::from(g.desqueeze);
    let (fx, fy) = if sh > sw { (1.0, by) } else { (by, 1.0) };
    let (w, h) = (sw * fx, sh * fy);
    let (pw, ph) = if g.turns % 2 == 1 { (h, w) } else { (w, h) };
    // The tilts' row, scaled by the strength.
    let shown = f64::from(g.strength) / 100.0;
    let kh = shown * f64::from(g.horizontal).to_radians().tan() / (pw / 2.0);
    let kv = -shown * f64::from(g.vertical).to_radians().tan() / (ph / 2.0);
    let (dx, dy) = (r.0 - pw / 2.0, r.1 - ph / 2.0);
    // The stretched axis reads that much less of the source; the
    // shear is its tangent off the diagonal.
    let stretch = f64::from(g.stretch) / 100.0;
    let (ax, ay) = if stretch >= 0.0 {
        (1.0 / (1.0 + stretch), 1.0)
    } else {
        (1.0, 1.0 / (1.0 - stretch))
    };
    let lean = f64::from(g.shear).to_radians().tan();
    let (dx, dy) = (ax * dx + lean * dy, lean * dx + ay * dy);
    let d = 1.0 + kh * dx + kv * dy;
    let (x, y) = (dx / d, dy / d);
    let (s, c) = f64::from(g.angle).to_radians().sin_cos();
    let (x, y) = (c * x - s * y, s * x + c * y);
    let (x, y) = match g.turns % 4 {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    };
    let x = if g.flip { -x } else { x };
    ((w / 2.0 + x) / fx, (h / 2.0 + y) / fy)
}

/// A view's center carried from one frame laid out to another, under
/// random turns, mirrors, angles, keystones, stretches, shears,
/// desqueezes, and crops, shown cropped or whole: wherever the new frame holds it unclamped, it is over
/// the same source pixel, measured by [`plane_to_source`].
#[test]
fn a_carried_center_stays_over_the_same_source_pixel() {
    use greycard_edit::geometry::{Aspect, Crop};
    let (sw, sh) = (6000.0f32, 4000.0f32);
    let mut seed = 0x5eedu64;
    let mut rnd = |a: f32, b: f32| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        a + (b - a) * ((seed >> 40) as f32 / (1u64 << 24) as f32)
    };
    let of = Some((PathBuf::from("/nowhere/IMG_0000.CR3"), None));
    let laid = |rnd: &mut dyn FnMut(f32, f32) -> f32| {
        let w = rnd(0.1, 0.6);
        let h = rnd(0.1, 0.6);
        let geometry = Geometry {
            turns: rnd(0.0, 4.0) as u8 % 4,
            flip: rnd(0.0, 1.0) < 0.5,
            angle: rnd(-45.0, 45.0),
            vertical: rnd(-20.0, 20.0),
            horizontal: rnd(-20.0, 20.0),
            stretch: rnd(-30.0, 30.0),
            shear: rnd(-10.0, 10.0),
            strength: rnd(0.0, 100.0),
            desqueeze: [1.0, 1.33, 2.0][rnd(0.0, 3.0) as usize % 3],
            crop: (rnd(0.0, 1.0) < 0.5).then(|| Crop {
                x: rnd(0.0, 1.0 - w),
                y: rnd(0.0, 1.0 - h),
                w,
                h,
            }),
            aspect: Aspect::Free,
            portrait: false,
            past_edge: false,
            fill_edge: false,
            decided: false,
        };
        let frame = if rnd(0.0, 1.0) < 0.3 {
            geometry.bounds(sw, sh)
        } else {
            geometry.frame(sw, sh, None)
        };
        owners::Laid {
            of: of.clone(),
            geometry,
            source: (sw, sh),
            turn: 0,
            frame,
        }
    };
    let source = |l: &owners::Laid, c: (f32, f32)| {
        plane_to_source(
            &l.geometry,
            (f64::from(sw), f64::from(sh)),
            (
                f64::from(l.frame.origin.0) + f64::from(c.0),
                f64::from(l.frame.origin.1) + f64::from(c.1),
            ),
        )
    };
    let (mut checked, mut worst) = (0, 0.0f64);
    for _ in 0..400 {
        let before = laid(&mut rnd);
        let now = laid(&mut rnd);
        let center = (rnd(0.0, before.frame.size.0), rnd(0.0, before.frame.size.1));
        let want = source(&before, center);
        if !(0.0..=f64::from(sw)).contains(&want.0) || !(0.0..=f64::from(sh)).contains(&want.1) {
            continue;
        }
        let Some(got) = carried_center(&before, &now, center) else {
            continue;
        };
        let held =
            got.0 > 0.0 && got.1 > 0.0 && got.0 < now.frame.size.0 && got.1 < now.frame.size.1;
        if !held {
            continue;
        }
        let at = source(&now, got);
        worst = worst.max(((at.0 - want.0).powi(2) + (at.1 - want.1).powi(2)).sqrt());
        checked += 1;
    }
    assert!(checked > 50, "only {checked} cases the new frame holds");
    assert!(worst < 0.05, "{worst} px off the source pixel");
}

/// A point turned with the frame's own turn lands where the shader
/// reads the texture of the develop that turn lags behind: the middle
/// of each texel is the middle of the pixel drawn from it.
#[test]
fn a_turned_point_is_the_shaders_turn() {
    let size = (6u32, 4u32);
    for lag in 0..4u8 {
        let turned = crate::placeholder::turned_size(size, lag);
        for y in 0..i64::from(turned.1) {
            for x in 0..i64::from(turned.0) {
                let (tx, ty) = crate::placeholder::texel_of((x, y), turned, lag);
                let at = turned_point(
                    (tx as f32 + 0.5, ty as f32 + 0.5),
                    (size.0 as f32, size.1 as f32),
                    lag,
                );
                assert_eq!(at, (x as f32 + 0.5, y as f32 + 0.5), "lag {lag}");
            }
        }
    }
}

/// Past 100% the view is smooth by default, at 125% and at 200%. The
/// Settings switch, flipped by its id, takes effect at once: with it
/// on, 200% is drawn as blocks and 125% is still smooth, a picture
/// pixel there being no whole number of physical pixels, at UI scales
/// of 1, 1.25, and 2; and off again, smooth. Read off the pixels the
/// renderer draws through the view the window builds
/// (`startup::develop_view`), at the zoom the window settles on.
#[test]
fn the_actual_pixels_switch_draws_blocks_at_whole_zooms_only() {
    use crate::panel::startup::{Drawn, develop_view};
    use crate::render::Renderer;
    let Some((device, queue)) = greycard_viewport::testing::device("the actual pixels switch")
    else {
        return;
    };
    // A checker with a ramp across, so every picture pixel differs
    // from the next and from its own neighbors' blend.
    let (w, h) = (64usize, 48usize);
    let image = greycard_core::image::WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let v = if (x + y) % 2 == 0 { 0.06 } else { 0.5 };
                [v, v * 0.8 + 0.004 * x as f32, 0.05 + 0.006 * y as f32]
            })
            .collect(),
    };
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&greycard_render::halves::Halves::from_image(&image, None));
    let (tw, th) = (60u32, 40u32);
    let center = (w as f32 / 2.0, h as f32 / 2.0);
    // How many pixels of a draw at `zoom` differ from the one to their
    // right in the same picture pixel: none for blocks.
    let mut apart = |app: &App, zoom: f32| -> usize {
        let edit = greycard_edit::Edit::default();
        let view = develop_view(
            app,
            &edit,
            Drawn {
                zoom,
                center,
                target: None,
                source: (w as f32, h as f32),
                frame: edit.geometry.frame(w as f32, h as f32, None),
                white: WhiteBase::IDENTITY.matrix,
                locals: Vec::new(),
                kind: crate::finish::Source::SCENE,
                tone: None,
                lag: 0,
                past: Default::default(),
            },
        );
        let target = renderer.render(tw, th, &view).0;
        let shot = renderer.read_back(&target).expect("read back");
        let pixel_of = |x: u32| ((x as f32 + 0.5 - tw as f32 / 2.0) / zoom + center.0).floor();
        (0..th)
            .flat_map(|y| (0..tw - 1).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                pixel_of(x) == pixel_of(x + 1) && shot.get_pixel(x, y) != shot.get_pixel(x + 1, y)
            })
            .count()
    };
    for scale in [1.0f32, 1.25, 2.0] {
        let (app, state, _worker) = hover_frame(scale);
        assert_eq!(app.window().scale_factor(), scale);
        let (vw, vh) = (
            app.get_view_width().max(1) as u32,
            app.get_view_height().max(1) as u32,
        );
        let (mx, my) = view_middle(&app);
        let mut apart_at = |level: f32| {
            app.invoke_zoom_to(level, mx, my);
            let zoom = effective_zoom(&state.borrow(), vw, vh);
            assert_eq!(zoom, level, "at {scale}");
            apart(&app, zoom)
        };
        assert!(!app.get_actual_pixels(), "off by default");
        assert!(apart_at(1.25) > 50, "125% at {scale}, by default");
        assert!(apart_at(2.0) > 50, "200% at {scale}, by default");
        app.invoke_settings_asked();
        app.set_settings_category("Interface".into());
        crate::testing::click_id(&app, "SettingsSheet::actual-pixels-toggle");
        assert!(app.get_actual_pixels(), "on at {scale}");
        assert_eq!(apart_at(2.0), 0, "200% at {scale}, on");
        assert_eq!(apart_at(3.0), 0, "300% at {scale}, on");
        assert!(apart_at(1.25) > 50, "125% at {scale}, on");
        assert!(apart_at(2.5) > 50, "250% at {scale}, on");
        crate::testing::click_id(&app, "SettingsSheet::actual-pixels-toggle");
        assert!(!app.get_actual_pixels(), "off again at {scale}");
        assert!(apart_at(2.0) > 50, "200% at {scale}, off again");
    }
}

/// A DR400 frame's edit, lifted two stops (`Edit::lift`), drawn on the
/// GPU through the view the window builds (`startup::develop_view`)
/// from the frame's kind as its develop lands it, unlifted, is the
/// export of the same edit on the CPU, within a level; and brighter
/// than the edit without its lift.
#[test]
fn a_lifted_edit_in_the_window_is_its_export() {
    use crate::panel::startup::{Drawn, develop_view};
    use crate::render::Renderer;
    use greycard_render::export::{Format, Pixels, Settings, Sharpen, Space};
    let Some((device, queue)) = greycard_viewport::testing::device("a lifted edit's view") else {
        return;
    };
    // A dim ramp, as a frame exposed two stops under is, read as the
    // GPU reads it (halves), so both sides start from one picture.
    let (w, h) = (48usize, 32usize);
    let half = |v: f32| half::f16::from_f32(v).to_f32();
    let image = greycard_core::image::WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let v = 0.003 + 0.0025 * x as f32;
                [v, v * 0.85 + 0.0008 * y as f32, v * 0.6].map(half)
            })
            .collect(),
    };
    let app = window(1);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&greycard_render::halves::Halves::from_image(&image, None));
    let kind = crate::finish::Source::SCENE;
    let settings = Settings {
        format: Format::Tiff,
        space: Space::Srgb.into(),
        sharpen: Sharpen::Off,
        dither: false,
        ..Default::default()
    };
    let export = |edit: &Edit| -> Vec<f32> {
        let r = greycard_render::export::render(
            &image,
            edit,
            &greycard_edit_io::Stores::user(),
            (w as u32, h as u32),
            &settings,
            &greycard_render::finish::Learned::new(),
            f32::INFINITY,
            None,
            kind,
            None,
            None,
        );
        assert_eq!((r.width, r.height), (w as u32, h as u32));
        let Pixels::Sixteen(p) = r.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        p.iter().map(|v| f32::from(*v) / 65535.0).collect()
    };
    let lifted = Edit {
        lift: greycard_edit::baseline::lift(Some(2.0)),
        ..Edit::default()
    };
    let view = develop_view(
        &app,
        &lifted,
        Drawn {
            zoom: 1.0,
            center: (w as f32 / 2.0, h as f32 / 2.0),
            target: None,
            source: (w as f32, h as f32),
            frame: lifted.geometry.frame(w as f32, h as f32, None),
            white: WhiteBase::IDENTITY.matrix,
            locals: Vec::new(),
            kind,
            tone: None,
            lag: 0,
            past: Default::default(),
        },
    );
    let target = renderer.render(w as u32, h as u32, &view).0;
    let shown = renderer.read_back(&target).expect("read back");
    let cpu = export(&lifted);
    let mut worst = 0.0f32;
    for y in 0..h {
        for x in 0..w {
            let gpu = shown.get_pixel(x as u32, y as u32);
            for k in 0..3 {
                let d = (f32::from(gpu[k]) / 255.0 - cpu[(y * w + x) * 3 + k]).abs();
                worst = worst.max(d);
            }
        }
    }
    assert!(
        worst < 1.5 / 255.0,
        "the window against the export: {worst}"
    );
    let mean = |p: &[f32]| p.iter().sum::<f32>() / p.len() as f32;
    let plain = export(&Edit::default());
    assert!(
        mean(&cpu) > mean(&plain) * 1.5,
        "{} {}",
        mean(&cpu),
        mean(&plain)
    );
}

/// With the actual pixels switch on, the wheel's clicks past 200% go
/// whole zoom to whole zoom, in and back out, and below 200% are the
/// ordinary steps; a pinch stays free. Off, the wheel is as it was. At
/// UI scales of 1, 1.25, and 2.
#[test]
fn the_wheel_steps_through_whole_zooms_with_the_switch_on() {
    for scale in [1.0f32, 1.25, 2.0] {
        let (app, state, _worker) = hover_frame(scale);
        let (mx, my) = view_middle(&app);
        let zoom = || state.borrow().develop.zoom;
        let wheel = |factor: f32| {
            app.invoke_zoom(factor, mx, my);
            zoom()
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        app.invoke_zoom_to(1.6, mx, my);
        let ins: Vec<f32> = (0..3).map(|_| wheel(1.25)).collect();
        assert!(
            near(ins[0], 2.0) && near(ins[1], 2.5),
            "off at {scale}: {ins:?}"
        );

        app.set_actual_pixels(true);
        app.invoke_zoom_to(1.28, mx, my);
        let ins: Vec<f32> = (0..4).map(|_| wheel(1.25)).collect();
        let outs: Vec<f32> = (0..4).map(|_| wheel(0.8)).collect();
        for (got, want) in ins.iter().zip([1.6f32, 2.0, 3.0, 4.0]) {
            assert!(near(*got, want), "in at {scale}: {ins:?}");
        }
        for (got, want) in outs.iter().zip([3.0f32, 2.0, 1.6, 1.28]) {
            assert!(near(*got, want), "out at {scale}: {outs:?}");
        }
        // From a zoom between whole ones: the next whole one that way.
        app.invoke_zoom_to(2.44, mx, my);
        assert!(near(wheel(1.25), 3.0), "in from 244% at {scale}");
        app.invoke_zoom_to(2.44, mx, my);
        assert!(near(wheel(0.8), 2.0), "out from 244% at {scale}");
        // From 100% in: no half-step under 200% past 160%.
        app.invoke_zoom_to(1.0, mx, my);
        let ladder: Vec<f32> = (0..5).map(|_| wheel(1.25)).collect();
        for (got, want) in ladder.iter().zip([1.25f32, 1.5625, 2.0, 3.0, 4.0]) {
            assert!(near(*got, want), "100% in at {scale}: {ladder:?}");
        }
        // A pinch is free.
        app.invoke_zoom_to(2.0, mx, my);
        assert!(near(wheel(1.3), 2.6), "a pinch at {scale}");
    }
}

/// The viewport shows a profile loaded from a file in the profile's
/// own matrix, as the export finishes it, and a key naming nothing it
/// can show (a name from another version, a file gone) in sRGB.
#[test]
fn the_viewport_takes_a_loaded_profiles_matrix() {
    let dir = crate::testing::scratch_dir("viewport-profile");
    let path = dir.join("wide");
    std::fs::write(
        &path,
        greycard_render::testing::matrix_profile(true, "Wide"),
    )
    .unwrap();
    let key = path.to_string_lossy().into_owned();
    let shown = shown_output(&key);
    let export::Output::File(p) = &shown else {
        panic!("{shown:?}")
    };
    assert_eq!(shown.matrix(), p.matrix());
    assert_ne!(shown.matrix(), export::Space::Srgb.matrix());
    assert_eq!(shown_output("Dot Gain 20%"), export::Space::Srgb);
    let gone = dir.join("gone.icc").to_string_lossy().into_owned();
    assert_eq!(shown_output(&gone), export::Space::Srgb);
    crate::testing::remove_dir_retry(&dir);
}

/// A frame open with a mask on it, chosen on the Masks tab, its
/// source known so a press on the picture maps to a point of it.
fn a_frame_with_a_mask() -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (3000, 2000);
        st.develop.center = (1500.0, 1000.0);
    }
    app.set_collapsed_curves(false);
    crate::testing::click_panel_tab(&app, "Masks");
    app.invoke_new_mask();
    (app, state, worker)
}

/// A drag across the picture, from the viewport's own (300, 300).
fn drag_on_picture(app: &App) {
    let base = i_slint_backend_testing::ElementHandle::find_by_element_type_name(app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let (x, y) = (base.x + 300.0, base.y + 300.0);
    crate::testing::drag(app, &[(x, y), (x + 10.0, y + 5.0), (x + 40.0, y + 15.0)]);
}

/// The brush strokes on the mask's shapes.
fn strokes(app: &App, state: &Rc<Shared>) -> usize {
    let st = state.borrow();
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    edit.adjustments[0]
        .mask
        .components
        .iter()
        .map(|c| match &c.shape {
            greycard_edit::mask::Shape::Brush { strokes } => strokes.len(),
            _ => 0,
        })
        .sum()
}

const CURVE_PICK: &str = "CurvesSection::pick-button";

/// Issue 363: the curve's dropper taken up, then the brush, and the
/// brush painted nothing, the dropper still in hand and given the
/// press. Taking the brush up puts the dropper down, and so does a
/// tab the dropper's button is not on.
#[test]
fn the_brush_taken_after_the_curves_dropper_paints() {
    // As reported: the dropper on the Develop tab, then Masks.
    let (app, state, _worker) = a_frame_with_a_mask();
    crate::testing::click_panel_tab(&app, "Develop");
    crate::testing::click_id(&app, CURVE_PICK);
    assert_eq!(app.get_picking(), "Curve");
    crate::testing::click_panel_tab(&app, "Masks");
    app.invoke_target_changed(1);
    crate::testing::add_shape_from_list(&app, "Brush");
    assert_eq!(app.get_placing(), "Brush");
    assert_eq!(app.get_picking(), "", "the dropper still in hand");
    drag_on_picture(&app);
    assert_eq!(strokes(&app, &state), 1, "the brush painted nothing");

    // On one tab: the mask's own curve's dropper, then the brush.
    let (app, state, _worker) = a_frame_with_a_mask();
    crate::testing::click_id(&app, CURVE_PICK);
    assert_eq!(app.get_picking(), "Curve");
    crate::testing::add_shape_from_list(&app, "Brush");
    assert_eq!(app.get_placing(), "Brush");
    assert_eq!(app.get_picking(), "", "the dropper still in hand");
    drag_on_picture(&app);
    assert_eq!(strokes(&app, &state), 1, "the brush painted nothing");
}

/// The other way round: the dropper taken after the brush puts the
/// brush down and has the press, and the brush taken again puts the
/// dropper down and paints.
#[test]
fn the_curves_dropper_taken_after_the_brush_puts_it_down() {
    let (app, state, _worker) = a_frame_with_a_mask();
    crate::testing::add_shape_from_list(&app, "Brush");
    assert_eq!(app.get_placing(), "Brush");
    crate::testing::click_id(&app, CURVE_PICK);
    assert_eq!(app.get_picking(), "Curve");
    assert_eq!(app.get_placing(), "", "the brush still in hand");
    drag_on_picture(&app);
    assert_eq!(
        strokes(&app, &state),
        0,
        "the brush painted under the dropper"
    );
    assert_eq!(app.get_picking(), "Curve", "a curve pick leaves it in hand");
    crate::testing::add_shape_from_list(&app, "Brush");
    assert_eq!(app.get_placing(), "Brush");
    assert_eq!(app.get_picking(), "", "the dropper still in hand");
    drag_on_picture(&app);
    assert_eq!(strokes(&app, &state), 1, "the brush painted nothing");
}

/// Issue 938: the curve's dropper stays in hand from pick to pick, and
/// over an undo of one, but goes down when a control of another section
/// moves, on a mask as on the global look, when another section is
/// reset, and when CURVES folds.
#[test]
fn the_curves_dropper_goes_down_when_its_section_is_left() {
    let (app, state, _worker) = a_frame_with_a_mask();
    let picking = || app.get_picking().to_string();
    for tab in ["Masks", "Develop"] {
        if app.get_shown_tab() != tab {
            crate::testing::click_panel_tab(&app, tab);
        }
        crate::testing::click_id(&app, CURVE_PICK);
        assert_eq!(picking(), "Curve", "{tab}");
        app.set_curve_mode("Point".into());
        app.invoke_curve_press(0.4, 0.4);
        app.invoke_curve_release();
        app.invoke_view_changed();
        assert_eq!(picking(), "Curve", "{tab}: its own section");
        app.set_exposure(app.get_exposure() + 0.5);
        app.invoke_view_changed();
        assert_eq!(picking(), "", "{tab}: the exposure moved");
    }

    // An edit put on the panel leaves it, and what moves from there
    // puts it down.
    crate::testing::click_id(&app, CURVE_PICK);
    {
        let mut st = state.borrow_mut();
        let mut edit = read_edit(&app, &st.develop.edit, None);
        edit.light.exposure = -1.0;
        crate::panel::edit::show_edit(&st, &edit, &app, None);
        st.develop.edit = edit;
    }
    app.invoke_curve_press(0.6, 0.6);
    app.invoke_curve_release();
    app.invoke_view_changed();
    assert_eq!(picking(), "Curve", "another edit on the panel");
    app.set_saturation(0.3);
    app.invoke_view_changed();
    assert_eq!(picking(), "", "the saturation moved");

    crate::testing::click_id(&app, CURVE_PICK);
    app.invoke_section_reset("curves".into());
    assert_eq!(picking(), "Curve", "its own reset");
    app.invoke_section_reset("light".into());
    assert_eq!(picking(), "", "another section's reset");

    crate::testing::click_id(&app, CURVE_PICK);
    assert_eq!(picking(), "Curve");
    app.set_collapsed_curves(true);
    crate::testing::settle(&app);
    assert_eq!(picking(), "", "CURVES folded");
}

/// What is in hand on the picture: a dropper, a shape (or a part's
/// picking), a repair tool, and the crop's tools, crop mode itself
/// only when none of its tools is.
fn in_hand(app: &App) -> Vec<String> {
    let mut held = Vec::new();
    for s in [app.get_picking(), app.get_placing(), app.get_retouch_mode()] {
        if !s.is_empty() {
            held.push(s.to_string());
        }
    }
    let tools = [
        (app.get_crop_draw_armed(), "Draw"),
        (app.get_level_mode(), "Level"),
        (!app.get_guide_mode().is_empty(), "Verticals"),
    ];
    held.extend(tools.iter().filter(|t| t.0).map(|t| t.1.to_string()));
    if app.get_crop_mode() && !tools.iter().any(|t| t.0) {
        held.push("Crop".into());
    }
    held
}

/// Where each dropper's button is, as the panel shows its sections
/// (`app.slint`'s `if section == ...`): by tab, with a mask chosen or
/// the global look. A tool off its button's panel goes down.
#[test]
fn a_droppers_button_is_where_its_section_is() {
    let tabs = [
        "Develop", "Crop", "Masks", "Retouch", "Effects", "Film", "Cull",
    ];
    for kind in [
        "White", "Curve", "Mixer", "Defringe", "Negative", "Range", "Focus", "Vignette", "Other",
    ] {
        for tab in tabs {
            for masked in [false, true] {
                let want = match (kind, tab) {
                    ("White" | "Curve" | "Mixer" | "Defringe", "Develop") => true,
                    ("White" | "Curve" | "Mixer" | "Range", "Masks") => masked,
                    // The lens blur's Pick focus, on the Effects tab.
                    ("Focus", "Effects") => true,
                    // The vignette's Pick center, beside it.
                    ("Vignette", "Effects") => true,
                    // The film base's Sample film base, with NEGATIVE.
                    ("Negative", "Film") => true,
                    _ => false,
                };
                assert_eq!(
                    dropper_on_tab(kind, tab, masked),
                    want,
                    "{kind} on {tab}, masked {masked}"
                );
            }
        }
    }
}

/// The Curves section is one element, on Develop and on a mask's
/// look alike, so its dropper's id finds one button on either tab, and
/// it is the tab's own: the global curve's, or the mask's.
#[test]
fn the_curves_dropper_is_one_button_on_either_tab() {
    let (app, state, _worker) = a_frame_with_a_mask();
    for tab in ["Masks", "Develop"] {
        // Clicking the already-active tool icon collapses the sidebar.
        if app.get_shown_tab() != tab {
            crate::testing::click_panel_tab(&app, tab);
        }
        if tab == "Masks" && state.borrow().develop.target.is_none() {
            app.invoke_target_changed(1);
        }
        // Scrolled into the panel's view first: the panel builds only
        // the sections in it.
        crate::testing::by_id(&app, CURVE_PICK);
        assert_eq!(crate::testing::count_id(&app, CURVE_PICK), 1, "{tab}");
        crate::testing::click_id(&app, CURVE_PICK);
        assert_eq!(app.get_picking(), "Curve", "{tab}");
        let masked = state.borrow().develop.target.is_some();
        assert_eq!(masked, tab == "Masks", "the button's look");
        app.invoke_stop_placing();
    }
}

/// How the sweep takes a tool up: as its button does, given the state.
type Arm = fn(&App, &Rc<Shared>);

/// The Sky's picks: a sky shape selected, then Pick in its settings.
fn sky(a: &App, _: &Rc<Shared>) {
    if a.get_component_kind() != "Sky" {
        a.invoke_add_shape("Sky".into(), "Add".into());
    }
    a.global::<crate::MasksState>().invoke_pick_toggled();
}

/// A part from the People menu, and its people back: two on the
/// picture, so the person is to be picked.
fn part(a: &App, state: &Rc<Shared>) {
    a.invoke_add_part("Lips".into(), "Add".into());
    let mut st = state.borrow_mut();
    let id = st.develop.edit.adjustments[0].id;
    st.develop.part_pending = Some(crate::panel::parts::Pending {
        id,
        part: crate::panel::parts::by_label("Lips").unwrap(),
        mode: greycard_edit::mask::Mode::Add,
    });
    let people = crate::panel::parts::tests::two();
    crate::panel::parts::people_found(&mut st, a, None, Ok((people, "CPU", 0.1)));
}

/// The tools that act on a press on the picture, by tab, each one's
/// name in hand, whether it is a mask's, and the way its button takes
/// it up. The first of each tab is the one taken across tabs. The
/// color wheels' Ctrl+click is no tool in hand: it reads only while
/// nothing else is.
const TOOLS: [(&str, &str, bool, Arm); 21] = [
    ("Curve", "Develop", false, |a, _| {
        crate::testing::click_id(a, CURVE_PICK)
    }),
    ("White", "Develop", false, |a, _| {
        a.invoke_pick_started("White".into())
    }),
    ("Mixer", "Develop", false, |a, _| {
        a.invoke_pick_started("Mixer".into())
    }),
    ("Defringe", "Develop", false, |a, _| {
        a.invoke_pick_started("Defringe".into())
    }),
    ("Brush", "Masks", true, |a, _| {
        crate::testing::add_shape_from_list(a, "Brush")
    }),
    ("Curve", "Masks", true, |a, _| {
        crate::testing::click_id(a, CURVE_PICK)
    }),
    ("White", "Masks", true, |a, _| {
        a.invoke_pick_started("White".into())
    }),
    ("Mixer", "Masks", true, |a, _| {
        a.invoke_pick_started("Mixer".into())
    }),
    ("Range", "Masks", true, |a, _| {
        a.invoke_pick_started("Range".into())
    }),
    ("Linear", "Masks", true, |a, _| {
        a.invoke_add_shape("Linear".into(), "Add".into())
    }),
    ("Radial", "Masks", true, |a, _| {
        a.invoke_add_shape("Radial".into(), "Add".into())
    }),
    ("Object", "Masks", true, |a, _| {
        a.invoke_add_shape("Object".into(), "Add".into())
    }),
    ("Sky", "Masks", true, sky),
    ("Part", "Masks", true, part),
    ("Heal", "Retouch", false, |a, _| {
        a.invoke_retouch_toggled("Heal".into())
    }),
    ("Clone", "Retouch", false, |a, _| {
        a.invoke_retouch_toggled("Clone".into())
    }),
    ("Fill", "Retouch", false, |a, _| {
        a.invoke_retouch_toggled("Fill".into())
    }),
    ("Crop", "Crop", false, |a, _| {
        if !a.get_crop_mode() {
            crate::testing::click_id(a, "CropSection::crop-done-button");
        }
    }),
    ("Draw", "Crop", false, |a, _| {
        crate::testing::click_id(a, "CropSection::draw-button")
    }),
    ("Level", "Crop", false, |a, _| {
        crate::testing::click_id(a, "RotateSection::level-button")
    }),
    ("Verticals", "Crop", false, |a, _| {
        crate::testing::click_id(a, "PerspectiveSection::verticals-button")
    }),
];

/// Pairs of tools on the picture, each taken up as a person does, on
/// its own tab and over a mask where it is a mask's: every pair on one
/// tab, and one pair for each way across tabs (the tabs' own put-down
/// is the same for every tool; `a_droppers_button_is_where_its_section_is`
/// has the droppers'). After the second, it alone is in hand; crop mode
/// under one of its own tools taken first is that tool's.
#[test]
fn of_two_tools_on_the_picture_only_the_last_is_in_hand() {
    let (app, state, _worker) = a_frame_with_a_mask();
    // The Fill's model in a store of the test's own; the People model
    // and the generative remove not offered, so no sheet comes up over
    // the panel.
    let dir = crate::testing::scratch_dir("tools-on-the-picture");
    let store = greycard_ai::Store::at(&dir);
    for f in greycard_ai::FILL.files {
        let path = store.path(&greycard_ai::FILL, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
    {
        let mut st = state.borrow_mut();
        st.develop.store = Some(store);
        st.sheets.fetching = true;
        st.sheets.remove_offered = true;
    }
    let take = |(name, tab, masked, arm): (&str, &str, bool, Arm)| {
        if app.get_panel_tab() != tab {
            crate::testing::click_panel_tab(&app, tab);
        }
        if masked && app.get_target() != 1 {
            app.invoke_target_changed(1);
        }
        arm(&app, &state);
        in_hand(&app).iter().any(|h| h == name) || (name == "Crop" && app.get_crop_mode())
    };
    let first_of = |tab: &str| TOOLS.into_iter().find(|t| t.1 == tab).unwrap();
    let mut pairs = Vec::new();
    for first in TOOLS {
        for second in TOOLS {
            if first.1 == second.1 && first.0 != second.0 {
                pairs.push((first, second));
            }
        }
    }
    let tabs = ["Develop", "Masks", "Retouch", "Crop"];
    for a in tabs {
        for b in tabs {
            if a != b {
                pairs.push((first_of(a), first_of(b)));
            }
        }
    }
    let mut wrong = Vec::new();
    for &(first, second) in &pairs {
        // Everything put down: Esc's way, and the crop's by leaving
        // its tab.
        app.invoke_stop_placing();
        if app.get_panel_tab() == "Crop" {
            crate::testing::click_panel_tab(&app, "Develop");
        }
        assert!(in_hand(&app).is_empty(), "{:?}", in_hand(&app));
        assert!(take(first), "{} on {} not taken up", first.0, first.1);
        let taken = take(second);
        let held = in_hand(&app);
        let crop_under_its_tool = second.0 == "Crop" && first.1 == "Crop";
        if !taken || held.len() > 1 || (!crop_under_its_tool && held != [second.0]) {
            wrong.push(format!(
                "{} on {}, then {} on {}: {held:?}",
                first.0, first.1, second.0, second.1
            ));
        }
    }
    crate::testing::remove_dir_retry(&dir);
    assert_eq!(pairs.len(), 132);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The output sharpen's Show mask reaches the view as the capture
/// sharpen's does: on with its toggle, and off while its section is,
/// the toggle kept for when it comes back on.
#[test]
fn the_output_sharpens_show_mask_reaches_the_view() {
    use crate::panel::startup::{Drawn, develop_view};
    let app = window(1);
    let edit = Edit::default();
    let view = |app: &App| {
        develop_view(
            app,
            &edit,
            Drawn {
                zoom: 1.0,
                center: (16.0, 12.0),
                target: None,
                source: (32.0, 24.0),
                frame: edit.geometry.frame(32.0, 24.0, None),
                white: WhiteBase::IDENTITY.matrix,
                locals: Vec::new(),
                kind: crate::finish::Source::SCENE,
                tone: None,
                lag: 0,
                past: Default::default(),
            },
        )
        .show_output_sharpen
    };
    app.set_output_sharpen_enabled(true);
    assert!(!view(&app), "off at the start");
    app.set_show_output_sharpen_mask(true);
    assert!(view(&app), "on with its toggle");
    app.set_output_sharpen_enabled(false);
    assert!(!view(&app), "off with its section");
    assert!(app.get_show_output_sharpen_mask(), "the toggle kept");
    app.set_output_sharpen_enabled(true);
    assert!(view(&app));
}

/// A pointer over a view pixel maps to the source position the
/// renderer draws there, so a pick near a pixel's edge takes that pixel
/// and not its neighbor: the hit testing goes through the center the
/// picture is drawn about (`magnify::aligned_center`), not the one a
/// drag left between pixels. At 1:1, 1.5x, 2x, and the fit, frames of
/// an even and an odd size, a center a drag left at a fraction,
/// uncropped and under a crop whose origin falls between pixels, where
/// the source position, the center plus the crop's origin, is what is
/// put on the grid.
#[test]
fn a_pointer_maps_to_the_frame_pixel_drawn_under_it() {
    use greycard_viewport::render::{View, magnify};
    let (app, state, _worker) = hover_frame(1.0);
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let crops = [None, Some((0.1234567f32, 0.2345678f32, 0.6f32, 0.5f32))];
    for crop in crops {
        app.set_geo_has_crop(crop.is_some());
        if let Some((x, y, w, h)) = crop {
            app.set_geo_crop_x(x);
            app.set_geo_crop_y(y);
            app.set_geo_crop_w(w);
            app.set_geo_crop_h(h);
        }
        for size in [(6000u32, 4000u32), (6001, 4001)] {
            let (sw, sh) = (size.0 as f32, size.1 as f32);
            let geometry = crate::panel::crop::read_geometry(&app);
            assert_eq!(
                geometry.crop.is_some(),
                crop.is_some(),
                "{crop:?}: the crop is read"
            );
            let frame = geometry.frame(sw, sh, None);
            if crop.is_some() {
                assert!(
                    frame.origin.0.fract() != 0.0 && frame.origin.1.fract() != 0.0,
                    "{size:?}: the crop's origin {:?} is between pixels",
                    frame.origin
                );
            }
            for zoom in [1.0f32, 1.5, 2.0, 0.0] {
                {
                    let mut st = state.borrow_mut();
                    st.develop.shown_size = size;
                    st.develop.source_size = size;
                    st.develop.image_size = (frame.size.0 as u32, frame.size.1 as u32);
                    st.develop.zoom = zoom;
                    st.develop.center = (2345.37, 1777.71);
                    st.develop.laid = Some(crate::owners::Laid {
                        of: None,
                        geometry: geometry.clone(),
                        source: (sw, sh),
                        turn: 0,
                        frame,
                    });
                }
                let st = state.borrow();
                let z = effective_zoom(&st, vw, vh);
                let view = View {
                    zoom: z,
                    center: st.develop.center,
                    frame_origin: frame.origin,
                    on_grid: true,
                    ..View::blank()
                };
                let drawn = magnify::aligned_center(&view, (0, 0, vw, vh));
                let mut checked = 0;
                for k in 0..97u32 {
                    let (i, j) = ((k * 37) % vw, (k * 53) % vh);
                    let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
                    // The shader's source position at that pixel's
                    // center.
                    let want = (
                        (x - vw as f32 / 2.0) / z + drawn.0 + frame.origin.0,
                        (y - vh as f32 / 2.0) / z + drawn.1 + frame.origin.1,
                    );
                    if want.0 < 0.0 || want.1 < 0.0 {
                        continue;
                    }
                    let got = view_to_source(&st, &app, x, y);
                    let got = (got.0 * sw, got.1 * sw);
                    assert!(
                        (got.0 - want.0).abs() < 2e-3 && (got.1 - want.1).abs() < 2e-3,
                        "{crop:?} {size:?} at {zoom}: pixel ({i}, {j}) maps to {got:?}, drawn {want:?}"
                    );
                    // The source pixel, but on a pixel's very edge,
                    // which the bilinear reads both sides of.
                    let edge = |v: f32| (v - v.round()).abs() < 1e-2;
                    if !edge(want.0) && !edge(want.1) {
                        assert_eq!(
                            (got.0.floor(), got.1.floor()),
                            (want.0.floor(), want.1.floor()),
                            "{crop:?} {size:?} at {zoom}: pixel ({i}, {j})"
                        );
                    }
                    checked += 1;
                }
                assert!(checked > 50, "{crop:?} {size:?} at {zoom}");
                // At 1:1 every pixel's center reads a source pixel's
                // center: the source's own pixels, cropped or not.
                if zoom == 1.0 {
                    let at = view_to_source(&st, &app, 100.5, 70.5);
                    for v in [at.0 * sw, at.1 * sw] {
                        assert!(
                            (v - 0.5 - (v - 0.5).round()).abs() < 2e-3,
                            "{crop:?} {size:?}: 1:1 reads {v}, between pixels"
                        );
                    }
                }
            }
        }
    }
}

/// A click within half a pixel of the picture's edge, on the picture as
/// drawn but off it where the center a drag left would put it, zooms as
/// a press there pans (`picture_at`): a click to fit and a middle click
/// to 200% test the drawn center too.
#[test]
fn a_click_at_the_drawn_edge_zooms_as_a_press_there_pans() {
    let (app, state, _worker) = hover_frame(1.0);
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    // At 1.5x the frame's left edge falls at 10.4 by the center as it
    // is, and at 10 drawn: a click at 10.2 is on the drawn picture.
    let zoom = 1.5f32;
    let center = ((vw as f32 / 2.0 - 10.4) / zoom, 2000.0);
    let (x, y) = (10.2f32, vh as f32 / 2.0);
    let set = || {
        let mut st = state.borrow_mut();
        st.develop.zoom = zoom;
        st.develop.zoom_back = None;
        st.develop.center = center;
    };
    set();
    {
        let st = state.borrow();
        assert!(picture_at(&st, &app, x, y), "a press there pans");
        assert!(
            !zoom::on_picture((x, y), (vw, vh), zoom, center, st.develop.image_size),
            "off the picture by the center as it is"
        );
    }
    app.invoke_toggle_zoom(x, y);
    assert_eq!(state.borrow().develop.zoom, 0.0, "a click goes to fit");
    set();
    app.invoke_toggle_zoom_200(x, y);
    assert_eq!(state.borrow().develop.zoom, 2.0, "a middle click to 200%");
}

/// A zoom about the pointer keeps the frame pixel drawn under it under
/// it, to within half a view pixel: a click from the fit to 1:1, then a
/// wheel from 1:1 to twice. The view is drawn about its center put on
/// the grid, up to half a view pixel from the center a drag left, which
/// at a fit of a fifth is two and a half frame pixels; anchored on the
/// center as it is, a click to 1:1 landed that far off.
#[test]
fn a_zoom_about_the_pointer_keeps_the_pixel_drawn_under_it() {
    let (app, state, _worker) = hover_frame(1.0);
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    // The frame position drawn under view point `p`, and the zoom.
    let under = |p: (f32, f32)| {
        let st = state.borrow();
        let z = effective_zoom(&st, vw, vh);
        let c = drawn_center(&st, vw, vh);
        (
            (
                (p.0 - vw as f32 / 2.0) / z + c.0,
                (p.1 - vh as f32 / 2.0) / z + c.1,
            ),
            z,
        )
    };
    let fit = {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        effective_zoom(&st, vw, vh)
    };
    assert!(fit < 0.5, "a fit of {fit}");
    // A center a drag left 0.45 of a view pixel off the grid.
    let off = |t: u32, c: f32| {
        let k = (t as f32 / 2.0 - c * fit).round();
        (t as f32 / 2.0 - (k + 0.45)) / fit
    };
    state.borrow_mut().develop.center = (off(vw, 3000.0), off(vh, 2000.0));
    let p = (vw as f32 * 0.3 + 0.37, vh as f32 * 0.6 + 0.21);
    for (what, go) in [
        ("a click from the fit to 1:1", 0usize),
        ("a wheel from 1:1 to twice", 1),
    ] {
        let (before, _) = under(p);
        match go {
            0 => app.invoke_zoom_to(1.0, p.0, p.1),
            _ => app.invoke_zoom(2.0, p.0, p.1),
        }
        let (after, z) = under(p);
        assert!(z > fit, "{what}: zoomed to {z}");
        let moved = ((after.0 - before.0) * z, (after.1 - before.1) * z);
        assert!(
            moved.0.abs() <= 0.5 + 1e-3 && moved.1.abs() <= 0.5 + 1e-3,
            "{what}: the pixel under the pointer moved {moved:?} view pixels"
        );
    }
    assert_eq!(state.borrow().develop.zoom, 2.0);
}

/// Light's Exposure is the shader's alone, but under the film (which
/// spends it on the negative, the finish putting none on the print)
/// or a Bloom (whose threshold reads it) the develop reads it: a move
/// asks for a develop there, and nowhere else (it did nothing under
/// the film). With `raw` a decoded frame behind it, so the engine's own
/// test decides.
fn exposure_develops(change: impl Fn(&mut Edit), raw: bool) -> bool {
    moving_develops(change, raw, |app| app.set_exposure(1.0))
}

/// Whether `act` on the panel, a change the shader draws, asks for a
/// develop of the open frame under the edit `change` makes.
fn moving_develops(change: impl Fn(&mut Edit), raw: bool, act: impl Fn(&App)) -> bool {
    use greycard_core::color::profile_from_frame;
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    if raw {
        let frame = daylight_frame();
        let profile = profile_from_frame(&frame).unwrap();
        state.borrow_mut().develop.frame = Some((Arc::new(frame), Box::new(profile)));
    }
    {
        let mut st = state.borrow_mut();
        let mut edit = st.develop.edit.clone();
        change(&mut edit);
        st.line_mut(0).expect("the open frame's line").record(edit);
        crate::panel::history::take_current_settled(&mut st, &app, &worker);
        st.develop.debounce.stop();
    }
    let before = state.borrow().develop.edit.light;
    act(&app);
    app.invoke_view_changed();
    let st = state.borrow();
    let asked = st.develop.debounce.running();
    assert_eq!(
        st.develop.edit.light != before,
        asked,
        "the develop's edit takes the move it develops"
    );
    drop(st);
    crate::STATE.with(|s| *s.borrow_mut() = None);
    asked
}

#[test]
fn lights_exposure_develops_under_the_film_or_a_bloom() {
    let film = |e: &mut Edit| {
        e.film.enabled = true;
        e.film.negative = "kodak_portra_400".into();
        e.film.paper = "kodak_portra_endura".into();
    };
    let bloom = |e: &mut Edit| {
        e.effects.bloom.enabled = true;
        e.effects.bloom.amount = 0.5;
    };
    // The film by the window's test only: on a raw the engine's list
    // decides, and whether the film is in it turns on the process's
    // film data, which other tests set.
    assert!(exposure_develops(film, false), "the film");
    for raw in [false, true] {
        assert!(exposure_develops(bloom, raw), "a Bloom, raw {raw}");
        assert!(!exposure_develops(|_| {}, raw), "neither, raw {raw}");
    }
}

/// Light's switch off takes the Exposure off the negative too: under
/// the film it asks for a develop, and without it it does not.
#[test]
fn lights_switch_develops_under_the_film() {
    let film = |e: &mut Edit| {
        e.light.exposure = 1.5;
        e.film.enabled = true;
        e.film.negative = "kodak_portra_400".into();
        e.film.paper = "kodak_portra_endura".into();
    };
    let off = |app: &App| app.set_light_enabled(false);
    assert!(moving_develops(film, false, off), "the film");
    assert!(
        !moving_develops(|e| e.light.exposure = 1.5, false, off),
        "no film"
    );
}
