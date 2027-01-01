use slint::Model;

use super::*;
use crate::testing::window;

/// The profiled Strength slider runs over the edit crate's range,
/// and a value at its new low end goes into the edit as it is.
#[test]
fn the_profiled_strength_slider_runs_over_the_edit_s_range() {
    let text =
        std::fs::read_to_string(std::path::Path::new(greycard_slint::PANEL_DIR).join("edit.slint"))
            .unwrap();
    let slider = text
        .split("EditSlider {")
        .find(|s| s.contains("label: @tr(\"Strength\");") && s.contains("denoise-strength"))
        .expect("the profiled Strength slider");
    let field = |name: &str| -> f32 {
        let at = slider.find(&format!("{name}: ")).expect(name) + name.len() + 2;
        slider[at..]
            .split(';')
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    assert_eq!(field("minimum"), greycard_edit::Noise::STRENGTH_MIN);
    assert_eq!(field("maximum"), greycard_edit::Noise::STRENGTH_MAX);
    assert_eq!(field("default"), greycard_edit::Noise::default().strength);

    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let mut edit = state.borrow().develop.edit.clone();
    edit.noise.strength = 0.1;
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_denoise_strength(), 0.1);
    assert_eq!(read_edit(&app, &edit, Some(0)).noise.strength, 0.1);
}

/// A slider moved tells the worker at once, before any develop is asked
/// for: the preview is drawn on the card the worker shares, and its
/// background work stands aside while the slider moves. A look slider
/// the shader draws alone (Exposure, `view-changed`) as much as one the
/// develop makes (`develop-changed`). Taken once the open (sent with the
/// select, and of a file not there, so over at once) has ended and the
/// worker has been quiet a while, so its word at the open's end is not
/// read for the slider's.
#[test]
fn a_slider_moved_tells_the_worker_at_once() {
    use std::time::{Duration, Instant};
    let app = window(1);
    let (_state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let edited = worker.edited();
    let quiet = Instant::now();
    while edited.idle_for() < Duration::from_millis(300) {
        assert!(
            quiet.elapsed() < Duration::from_secs(60),
            "the worker rests"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let before = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    app.set_exposure(0.4);
    app.invoke_view_changed();
    assert!(edited.touched_after(before), "a look slider");
    let before = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    app.invoke_develop_changed();
    assert!(edited.touched_after(before), "a develop slider");
    // Drags the window draws at every move without a develop control:
    // a pan, a crop's handle.
    let before = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    app.invoke_pan(4.0, 2.0);
    assert!(edited.touched_after(before), "a pan");
    let before = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    app.invoke_crop_dragged(0, 4.0, 2.0);
    assert!(edited.touched_after(before), "a crop's handle");
}

/// The learned blend's chroma slider has one name on both sides,
/// and the slider reads and writes the edit's field.
#[test]
fn the_learned_chroma_slider_has_one_name_and_carries_the_field() {
    let app = window(1);
    assert_eq!(
        app.global::<crate::NoiseWords>().get_chroma(),
        greycard_edit::LEARNED_CHROMA
    );
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let mut edit = state.borrow().develop.edit.clone();
    edit.noise.learned_strength = 0.4;
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_denoise_learned_chroma_strength(), 1.0);
    edit.noise.learned_chroma_strength = 0.3;
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_denoise_learned_chroma_strength(), 0.3);
    app.set_denoise_learned_chroma_strength(0.65);
    let read = read_edit(&app, &edit, Some(0));
    assert_eq!(read.noise.learned_chroma_strength, 0.65);
}

/// The Detail section's widest band has one name on both sides:
/// the Slint's slider reads its global, the history and the copy
/// sheet the edit crate's constant. And its slider reads and
/// writes the edit's field, the global's and a mask's.
#[test]
fn structure_has_one_name_and_its_sliders_carry_it() {
    let app = window(1);
    assert_eq!(
        app.global::<crate::DetailWords>().get_structure(),
        greycard_edit::STRUCTURE
    );
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let mut edit = state.borrow().develop.edit.clone();
    edit.detail.structure = 0.35;
    edit.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        ..Default::default()
    });
    edit.adjustments[0].look.detail.structure = -0.6;
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_detail_structure(), 0.35);
    assert_eq!(app.get_local_structure(), -0.6);
    let read = read_edit(&app, &edit, Some(0));
    assert_eq!(read.detail.structure, 0.35);
    assert_eq!(read.adjustments[0].look.detail.structure, -0.6);
}

/// The vignette's place is a choice under its sliders: a click on its
/// second half puts the vignette on the picture as shown, in the edit
/// the window reads, and a screen reader hears the option it is at;
/// an edit with it set shows it, and one without shows the scene.
#[test]
fn the_vignette_place_choice_carries_the_field() {
    use greycard_edit::vignette::Place;
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 2400.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_collapsed_vignette(false);
    app.set_panel_tab("Effects".into());
    crate::testing::settle(&app);
    assert_eq!(app.get_vignette_place(), "Scene");
    let choice = || {
        crate::testing::settle(&app);
        ElementHandle::find_by_element_id(&app, "VignetteSection::vignette-place-choice")
            .next()
            .expect("the vignette's place is drawn")
    };
    let row = choice();
    let (at, size) = (row.absolute_position(), row.size());
    crate::testing::click(&app, at.x + size.width * 0.75, at.y + size.height / 2.0);
    crate::testing::settle(&app);
    assert_eq!(app.get_vignette_place(), "Display", "the click chose");
    let read = read_edit(&app, &state.borrow().develop.edit, Some(0));
    assert_eq!(read.vignette.place, Place::Display);
    let checked: Vec<String> = choice()
        .query_descendants()
        .find_all()
        .into_iter()
        .filter(|e| e.accessible_checked() == Some(true))
        .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
        .collect();
    assert_eq!(checked, ["Overlay"]);

    let mut edit = state.borrow().develop.edit.clone();
    edit.vignette.place = Place::Scene;
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_vignette_place(), "Scene");
    assert_eq!(read_edit(&app, &edit, Some(0)).vignette.place, Place::Scene);
    edit.vignette.place = Place::Display;
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert_eq!(app.get_vignette_place(), "Display");
    assert_eq!(
        read_edit(&app, &edit, Some(0)).vignette.place,
        Place::Display
    );
}

/// The BLOOM, HALATION, and DIFFUSION sections' sliders and switches
/// carry the edit's fields both ways, each switch its own effect's; a
/// slider brought back to the step its value shows reads the edit's
/// own value, so a drag back to an Amount's zero is no op to the bit;
/// and every slider is drawn on the Effects tab, found by its element
/// id, in the order the sections list them.
#[test]
fn the_effects_sliders_carry_the_sections() {
    use greycard_edit::effects::{Bloom, Diffusion, Effects, Halation};
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_collapsed_bloom(false);
    app.set_collapsed_halation(false);
    app.set_collapsed_diffusion(false);
    app.set_panel_tab("Effects".into());
    crate::testing::settle(&app);
    let ids = [
        "BloomSection::bloom-amount-slider",
        "BloomSection::bloom-radius-slider",
        "BloomSection::bloom-threshold-slider",
        "HalationSection::halation-amount-slider",
        "HalationSection::halation-radius-slider",
        "HalationSection::halation-threshold-slider",
        "HalationSection::halation-hue-slider",
        "DiffusionSection::diffusion-amount-slider",
        "DiffusionSection::diffusion-radius-slider",
    ];
    let mut last = f32::MIN;
    for id in ids {
        let e = ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("{id} is drawn"));
        let y = e.absolute_position().y;
        assert!(y > last, "{id} under the one before");
        last = y;
    }

    let mut edit = state.borrow().develop.edit.clone();
    edit.effects = Effects {
        bloom: Bloom {
            enabled: true,
            amount: 0.42,
            radius: 0.0125,
            threshold: -2.5,
        },
        halation: Halation {
            enabled: false,
            amount: 0.3,
            radius: 0.0021,
            threshold: 0.75,
            hue: 20.0,
        },
        diffusion: Diffusion {
            enabled: true,
            amount: 0.55,
            radius: 0.04,
        },
    };
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert!(app.get_bloom_enabled() && !app.get_halation_enabled());
    assert!(app.get_diffusion_enabled());
    assert_eq!(app.get_bloom_threshold(), -2.5);
    assert_eq!(app.get_halation_threshold(), 0.75);
    assert_eq!(app.get_halation_hue(), 20.0);
    assert_eq!(app.get_diffusion_radius(), 0.04);
    // The Threshold shows in stops, signed, and the Radius as a plain
    // number, thousandths of the long edge.
    crate::testing::settle(&app);
    let said = |id: &str| {
        let section = match id.split('-').next() {
            Some("bloom") => "BloomSection",
            Some("halation") => "HalationSection",
            _ => "DiffusionSection",
        };
        ElementHandle::find_by_element_id(&app, &format!("{section}::{id}"))
            .next()
            .and_then(|e| e.accessible_value())
            .map(|v| v.to_string())
    };
    assert_eq!(said("bloom-threshold-slider").as_deref(), Some("-2.5 EV"));
    assert_eq!(
        said("halation-threshold-slider").as_deref(),
        Some("+0.75 EV")
    );
    assert_eq!(said("bloom-radius-slider").as_deref(), Some("12.5"));
    assert_eq!(said("diffusion-amount-slider").as_deref(), Some("55%"));
    assert_eq!(read_edit(&app, &edit, Some(0)).effects, edit.effects);
    // Each switch is its own effect's.
    app.set_diffusion_enabled(false);
    let read = read_edit(&app, &edit, Some(0)).effects;
    assert!(read.bloom.enabled && !read.halation.enabled && !read.diffusion.enabled);
    app.set_halation_enabled(true);
    let read = read_edit(&app, &edit, Some(0)).effects;
    assert!(read.bloom.enabled && read.halation.enabled && !read.diffusion.enabled);
    app.set_diffusion_enabled(true);
    app.set_halation_enabled(false);

    // A drag back to the zero's step, and to the Hue's degree.
    app.set_bloom_amount(0.0004);
    app.set_halation_hue(20.3);
    let mut from = edit.clone();
    from.effects.bloom.amount = 0.0;
    let read = read_edit(&app, &from, Some(0));
    assert_eq!(read.effects.bloom.amount, 0.0);
    assert_eq!(read.effects.halation.hue, 20.0);
    // A real move is the step it shows.
    app.set_diffusion_amount(0.334);
    assert_eq!(
        read_edit(&app, &from, Some(0)).effects.diffusion.amount,
        0.33
    );
    // The Threshold on its hundredths of a stop, the Radius on its tenths
    // of a thousandth of the long edge.
    app.set_bloom_threshold(-1.234);
    app.set_bloom_radius(0.00612);
    let read = read_edit(&app, &from, Some(0));
    assert_eq!(read.effects.bloom.threshold, -1.23);
    assert_eq!(read.effects.bloom.radius, 0.0061);
}

/// The LENS BLUR section's sliders carry the edit's fields both ways:
/// the Focus shown far to near over the disparity the edit holds, or
/// Auto, which a move of the slider leaves and its reset takes back; a
/// slider brought back to the step its value shows reads the edit's
/// own value; and every slider is drawn, found by its element id, in
/// the order the section lists them.
#[test]
fn the_lens_blur_sliders_carry_the_section() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_collapsed_lens_blur(false);
    app.set_panel_tab("Effects".into());
    crate::testing::settle(&app);
    let ids = [
        "lens-blur-amount-slider",
        "lens-blur-focus-slider",
        "lens-blur-range-slider",
        "lens-blur-boost-slider",
    ];
    let mut last = f32::MIN;
    for id in ids {
        let e = ElementHandle::find_by_element_id(&app, &format!("LensBlurSection::{id}"))
            .next()
            .unwrap_or_else(|| panic!("{id} is drawn"));
        let y = e.absolute_position().y;
        assert!(y > last, "{id} under the one before");
        last = y;
    }
    let said = |id: &str| {
        crate::testing::settle(&app);
        ElementHandle::find_by_element_id(&app, &format!("LensBlurSection::{id}"))
            .next()
            .and_then(|e| e.accessible_value())
            .map(|v| v.to_string())
    };

    // The default: off, Auto, and nothing read back but the default.
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, Some(0));
    assert!(!app.get_lens_blur_enabled() && app.get_lens_blur_auto());
    assert_eq!(said("lens-blur-focus-slider").as_deref(), Some("Auto"));
    assert_eq!(read_edit(&app, &plain, Some(0)).lens_blur, plain.lens_blur);

    let mut edit = plain.clone();
    edit.lens_blur = greycard_edit::LensBlur {
        enabled: true,
        amount: 0.73,
        focus: Some(0.374),
        range: 0.2,
        boost: 0.4,
        ..Default::default()
    };
    show_edit(&state.borrow(), &edit, &app, Some(0));
    assert!(app.get_lens_blur_enabled() && !app.get_lens_blur_auto());
    assert_eq!(said("lens-blur-amount-slider").as_deref(), Some("73"));
    assert_eq!(said("lens-blur-focus-slider").as_deref(), Some("63"));
    assert_eq!(said("lens-blur-range-slider").as_deref(), Some("20"));
    assert_eq!(read_edit(&app, &edit, Some(0)).lens_blur, edit.lens_blur);

    // A move of the Focus is the step it shows, and leaves Auto.
    app.set_lens_blur_far(0.204);
    let read = read_edit(&app, &edit, Some(0)).lens_blur;
    assert!((read.focus.unwrap() - 0.8).abs() < 1e-6, "{read:?}");
    // Auto again, as the slider's reset sets it.
    app.set_lens_blur_auto(true);
    assert_eq!(read_edit(&app, &edit, Some(0)).lens_blur.focus, None);
    // A drag of the Amount back to the step its value shows.
    app.set_lens_blur_amount(0.7304);
    assert_eq!(read_edit(&app, &edit, Some(0)).lens_blur.amount, 0.73);
}

/// One section open at a time: off, sections open side by side;
/// on, opening one, by its header or by the settings' restore,
/// folds the others of the tab and leaves the panes' alone.
#[test]
fn one_section_open_folds_the_tabs_others() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let settle = |app: &App| {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        slint::platform::update_timers_and_animations();
    };
    assert_eq!(app.get_panel_tab(), "Develop");
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    settle(&app);
    app.set_collapsed_light(false);
    app.set_collapsed_color(false);
    app.set_collapsed_history(false);
    settle(&app);
    assert!(
        !app.get_collapsed_light() && !app.get_collapsed_color(),
        "off: both open"
    );

    app.set_one_section(true);
    app.set_collapsed_sharpen(false);
    settle(&app);
    assert!(!app.get_collapsed_sharpen());
    assert!(
        app.get_collapsed_light() && app.get_collapsed_color(),
        "on: the rest fold"
    );
    assert!(
        !app.get_collapsed_history(),
        "the left pane's are not the panel's"
    );
    app.set_collapsed_light(false);
    settle(&app);
    assert!(!app.get_collapsed_light() && app.get_collapsed_sharpen());
    // Folding one opens nothing.
    app.set_collapsed_light(true);
    settle(&app);
    assert!(read_folds(&app).iter().any(|f| f == "sharpen"));

    // METADATA opened in Library's right sidebar shares its fold with
    // the Develop Info tab's, not the Develop Edit tab's sections.
    app.set_collapsed_sharpen(false);
    settle(&app);
    assert!(app.get_collapsed_metadata());
    app.set_grid_open(true);
    settle(&app);
    app.set_collapsed_metadata(false);
    settle(&app);
    assert!(!app.get_collapsed_metadata());
    assert!(
        !app.get_collapsed_sharpen(),
        "Library's METADATA folded the panel"
    );
    // Back in Develop, an opening folds Develop's sections, not METADATA.
    app.set_grid_open(false);
    settle(&app);
    app.set_collapsed_light(false);
    settle(&app);
    assert!(app.get_collapsed_sharpen() && !app.get_collapsed_metadata());
}

/// One section open at a time over a fold two tabs share: LIGHT
/// opened on a mask folds Develop's SHARPEN, unmade there, so
/// Develop comes back with LIGHT alone open (issue 143), and the
/// other way round.
#[test]
fn a_fold_two_tabs_share_folds_the_other_tabs_sections() {
    use crate::testing::{click, settle};
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_one_section(true);
    settle(&app);
    let header = |section: &str| {
        let (at, size) = crate::testing::header(&app, section);
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        for _ in 0..6 {
            settle(&app);
        }
    };
    let open = || -> Vec<&str> {
        FOLDS
            .iter()
            .filter(|(_, get, _)| !get(&app))
            .map(|(n, _, _)| *n)
            .collect()
    };
    header("SharpenSection");
    app.set_adjustment_names(
        std::rc::Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("Global"),
            "Mask 1".into(),
        ]))
        .into(),
    );
    app.set_target(1);
    app.set_panel_tab("Masks".into());
    settle(&app);
    header("LightSection");
    app.set_panel_tab("Develop".into());
    settle(&app);
    assert_eq!(open(), ["light"], "Develop shows one open");

    // And back the other way: LIGHT opened on Develop folds the
    // mask's MASK.
    app.set_panel_tab("Masks".into());
    settle(&app);
    app.set_collapsed_mask(false);
    settle(&app);
    app.set_panel_tab("Develop".into());
    settle(&app);
    header("LightSection");
    app.set_panel_tab("Masks".into());
    settle(&app);
    assert_eq!(open(), ["light"], "Masks shows one open");
}

/// One section open at a time over GRAIN, which the Effects tab and a
/// mask share: GRAIN opened on the Effects tab folds the mask's LIGHT,
/// unmade there, so the Masks tab shows one open; and LIGHT opened on
/// Develop folds GRAIN, so Masks shows LIGHT alone.
#[test]
fn grain_shared_by_effects_and_a_mask_leaves_one_open() {
    use crate::testing::{click, settle};
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_one_section(true);
    settle(&app);
    let header = |section: &str| {
        let (at, size) = crate::testing::header(&app, section);
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        for _ in 0..6 {
            settle(&app);
        }
    };
    let open = || -> Vec<&str> {
        FOLDS
            .iter()
            .filter(|(_, get, _)| !get(&app))
            .map(|(n, _, _)| *n)
            .collect()
    };
    app.set_adjustment_names(
        std::rc::Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("Global"),
            "Mask 1".into(),
        ]))
        .into(),
    );
    app.set_target(1);
    app.set_panel_tab("Masks".into());
    settle(&app);
    header("LightSection");
    app.set_panel_tab("Effects".into());
    settle(&app);
    header("GrainSection");
    assert_eq!(open(), ["grain"], "the Effects tab's GRAIN folds LIGHT");
    app.set_panel_tab("Masks".into());
    settle(&app);
    assert_eq!(open(), ["grain"], "Masks shows one open");

    app.set_panel_tab("Develop".into());
    settle(&app);
    header("LightSection");
    assert_eq!(open(), ["light"], "Develop's LIGHT folds GRAIN");
    app.set_panel_tab("Masks".into());
    settle(&app);
    assert_eq!(open(), ["light"], "Masks shows one open");
}

/// A window for one section open at a time over the Masks tab: every
/// section folded but the masks' list, the rule on or off.
fn one_open_window(
    on: bool,
    files: Vec<std::path::PathBuf>,
) -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = crate::testing::state_for(&app, files);
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_collapsed_adjustments(false);
    app.set_one_section(on);
    crate::testing::settle(&app);
    (app, state, worker)
}

/// The sections open, by name, made or not.
fn open_folds(app: &App) -> Vec<&'static str> {
    FOLDS
        .iter()
        .filter(|(_, get, _)| !get(app))
        .map(|(n, _, _)| *n)
        .collect()
}

/// Settled after a click: the folds' animations run out.
fn settled(app: &App) {
    for _ in 0..6 {
        crate::testing::settle(app);
    }
}

fn click_header(app: &App, section: &str) {
    let (at, size) = crate::testing::header(app, section);
    crate::testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    settled(app);
}

fn click_new_mask(app: &App) {
    crate::testing::new_mask(app);
    settled(app);
}

fn show_tab(app: &App, tab: &str) {
    crate::testing::click_panel_tab(app, tab);
    settled(app);
}

fn choose_mask(app: &App, i: usize) {
    crate::testing::click_key(app, "AdjustmentsList::mask-item", i);
    settled(app);
}

/// One section open at a time, and the first mask made while LIGHT
/// is open: MASK is made open with LIGHT, and MASK, asked for, is the
/// one open (issue 211), then and after a mask is chosen again.
#[test]
fn new_mask_with_none_chosen_opens_mask_alone() {
    let (app, _state, _worker) = one_open_window(true, Vec::new());
    click_header(&app, "LightSection");
    show_tab(&app, "Masks");
    click_new_mask(&app);
    assert_eq!(open_folds(&app), ["adjustments", "mask"]);
    // Another made, and the first chosen again.
    click_new_mask(&app);
    choose_mask(&app, 1);
    assert_eq!(open_folds(&app), ["adjustments", "mask"], "chosen again");
}

/// The other way round: a mask made first, then LIGHT opened by its
/// header on the Masks tab folds MASK, and MASK opened again folds
/// LIGHT (issue 211).
#[test]
fn light_opened_after_a_mask_is_made_folds_mask() {
    let (app, _state, _worker) = one_open_window(true, Vec::new());
    show_tab(&app, "Masks");
    click_new_mask(&app);
    assert_eq!(open_folds(&app), ["adjustments", "mask"]);
    click_header(&app, "LightSection");
    assert_eq!(open_folds(&app), ["adjustments", "light"]);
    click_header(&app, "AdjustmentsSection");
    assert_eq!(open_folds(&app), ["adjustments", "mask"]);
}

/// One section open at a time, and MASK and LIGHT left open while
/// no section of the mask's was made (as a restored session leaves
/// them): a mask chosen in the list, by the edit (undo, redo), or
/// made with a shape in hand shows MASK alone, since a mask is what was asked for.
#[test]
fn a_mask_chosen_or_made_shows_mask_alone_over_folds_set_unmade() {
    let both_open = |app: &App| {
        app.set_collapsed_light(false);
        crate::testing::settle(app);
        app.set_collapsed_mask(false);
        crate::testing::settle(app);
    };

    // Chosen in the list.
    let (app, _state, _worker) = one_open_window(true, Vec::new());
    show_tab(&app, "Masks");
    click_new_mask(&app);
    click_new_mask(&app);
    both_open(&app);
    choose_mask(&app, 1);
    assert_eq!(
        open_folds(&app),
        ["adjustments", "mask"],
        "chosen in the list"
    );

    // Chosen by the edit, from Develop.
    let (app, state, _worker) = one_open_window(true, Vec::new());
    show_tab(&app, "Masks");
    click_new_mask(&app);
    show_tab(&app, "Develop");
    both_open(&app);
    let edit = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &edit, &app, Some(0));
    settled(&app);
    assert_eq!(
        (app.get_panel_tab().as_str(), app.get_target()),
        ("Masks", 1)
    );
    assert_eq!(
        open_folds(&app),
        ["adjustments", "mask"],
        "chosen by the edit"
    );

    // Made with a shape in hand, as Shift+M makes one, from Develop.
    let (app, _state, _worker) = one_open_window(true, crate::testing::folder(1));
    app.invoke_select(0);
    settled(&app);
    both_open(&app);
    crate::testing::linear_in_hand(&app);
    settled(&app);
    assert_eq!(
        (app.get_panel_tab().as_str(), app.get_target()),
        ("Masks", 1)
    );
    assert_eq!(
        open_folds(&app),
        ["adjustments", "mask"],
        "made with a shape in hand"
    );
}

/// One section open at a time, a mask chosen, and a section of its
/// other than LIGHT opened by its header (MASK folds): a second mask
/// made by New mask or with a shape in hand shows MASK alone, then and after either
/// mask is chosen again (issue 211).
#[test]
fn a_mask_made_over_a_chosen_masks_open_section_shows_mask_alone() {
    let sections = [
        ("GradingSection", "grading"),
        ("CurvesSection", "curves"),
        ("DetailSection", "detail"),
        ("GrainSection", "grain"),
    ];
    for by_m in [false, true] {
        for (section, fold) in sections {
            let how = format!(
                "{fold}, made by {}",
                if by_m { "a shape in hand" } else { "New mask" }
            );
            let (app, _state, _worker) = one_open_window(true, crate::testing::folder(1));
            app.invoke_select(0);
            settled(&app);
            show_tab(&app, "Masks");
            click_new_mask(&app);
            assert_eq!(open_folds(&app), ["adjustments", "mask"], "{how}: first");
            click_header(&app, section);
            assert_eq!(open_folds(&app), ["adjustments", fold], "{how}: opened");
            if by_m {
                crate::testing::linear_in_hand(&app);
                settled(&app);
            } else {
                click_new_mask(&app);
            }
            assert_eq!(app.get_target(), 2, "{how}: the second chosen");
            assert_eq!(open_folds(&app), ["adjustments", "mask"], "{how}: made");
            choose_mask(&app, 1);
            assert_eq!(app.get_target(), 1, "{how}: the first chosen");
            assert_eq!(
                open_folds(&app),
                ["adjustments", "mask"],
                "{how}: the first chosen again"
            );
            choose_mask(&app, 2);
            assert_eq!(
                open_folds(&app),
                ["adjustments", "mask"],
                "{how}: the second chosen again"
            );
        }
    }
}

/// One section open at a time, and two of Develop's sections left
/// open while Develop's were unmade (a restored session, another
/// tab): Develop shows one of them.
#[test]
fn sections_made_open_under_one_at_a_time_leave_one_open() {
    let (app, _state, _worker) = one_open_window(true, Vec::new());
    show_tab(&app, "Crop");
    app.set_collapsed_light(false);
    app.set_collapsed_sharpen(false);
    crate::testing::settle(&app);
    show_tab(&app, "Develop");
    assert_eq!(open_folds(&app), ["adjustments", "sharpen"]);
}

/// With the rule off, the same moves leave every section as it was.
#[test]
fn sections_made_open_with_the_rule_off_stay_open() {
    let (app, _state, _worker) = one_open_window(false, Vec::new());
    click_header(&app, "LightSection");
    show_tab(&app, "Masks");
    click_new_mask(&app);
    assert_eq!(open_folds(&app), ["adjustments", "mask", "light"]);
    // Another made, and the first chosen again.
    click_new_mask(&app);
    choose_mask(&app, 1);
    assert_eq!(open_folds(&app), ["adjustments", "mask", "light"]);
    show_tab(&app, "Crop");
    app.set_collapsed_sharpen(false);
    crate::testing::settle(&app);
    show_tab(&app, "Develop");
    assert_eq!(
        open_folds(&app),
        ["adjustments", "mask", "light", "sharpen"]
    );
}

/// One section open at a time turned on with three of Develop's
/// sections open: the last opened stays open and the others fold at
/// once (issue 669); an opening after folds the rest, and turning the
/// rule off folds nothing.
#[test]
fn turning_one_at_a_time_on_folds_all_but_the_last_opened() {
    let (app, _state, _worker) = one_open_window(false, Vec::new());
    // DETAIL opened last, between the others in the panel.
    app.set_collapsed_light(false);
    settled(&app);
    app.set_collapsed_sharpen(false);
    settled(&app);
    app.set_collapsed_detail(false);
    settled(&app);
    assert_eq!(
        open_folds(&app),
        ["adjustments", "light", "detail", "sharpen"]
    );
    app.set_one_section(true);
    settled(&app);
    assert_eq!(open_folds(&app), ["adjustments", "detail"]);
    click_header(&app, "LightSection");
    assert_eq!(open_folds(&app), ["adjustments", "light"]);
    app.set_one_section(false);
    settled(&app);
    assert_eq!(open_folds(&app), ["adjustments", "light"]);
    app.set_collapsed_sharpen(false);
    settled(&app);
    assert_eq!(open_folds(&app), ["adjustments", "light", "sharpen"]);
}

/// The same, the rule turned on and a section opened while the grid
/// covers the panel: as the grid closes, one section is left open.
/// Here the panel's sections are unmade under the grid and made again
/// in the panel's order, so the last in it, SHARPEN, is the one.
#[test]
fn one_at_a_time_turned_on_under_the_grid_folds_as_it_closes() {
    let (app, _state, _worker) = one_open_window(false, Vec::new());
    app.set_collapsed_light(false);
    settled(&app);
    app.set_collapsed_sharpen(false);
    settled(&app);
    app.set_grid_open(true);
    settled(&app);
    app.set_one_section(true);
    settled(&app);
    app.set_collapsed_detail(false);
    settled(&app);
    assert_eq!(
        open_folds(&app),
        ["adjustments", "light", "detail", "sharpen"],
        "the grid over the panel folds nothing"
    );
    app.set_grid_open(false);
    settled(&app);
    assert_eq!(open_folds(&app), ["adjustments", "sharpen"]);
}

/// The sharpen's Threshold slider runs 0 to 200 percent in steps of
/// one, RawTherapee's range, and shows a value at its top as such.
#[test]
fn the_sharpen_threshold_runs_to_200_percent() {
    use crate::testing::settle;
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_collapsed_sharpen(false);
    app.set_sharpen_auto_threshold(false);
    app.set_sharpen_threshold(2.0);
    settle(&app);
    let sliders: Vec<_> =
        ElementHandle::find_by_element_id(&app, "SharpenSection::threshold-slider").collect();
    assert_eq!(sliders.len(), 1, "the sharpen's Threshold, built once");
    let s = &sliders[0];
    assert_eq!(s.accessible_value_minimum(), Some(0.0));
    assert_eq!(s.accessible_value_maximum(), Some(2.0));
    assert_eq!(s.accessible_value_step(), Some(0.01));
    assert_eq!(s.accessible_value().as_deref(), Some("200%"));
}

/// One section open at a time: a section opened by its header,
/// with an open one above it folding, is brought into the panel's
/// view, its header first, rather than carried up out of sight.
#[test]
fn a_section_opened_under_one_at_a_time_comes_into_view() {
    use crate::testing::{click, settle};
    use i_slint_backend_testing::ElementHandle;
    let app = window(3);
    // Short, so the panel scrolls.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 640.0));
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_one_section(true);
    settle(&app);
    app.set_collapsed_light(false);
    settle(&app);
    let view = || {
        let v = ElementHandle::find_by_element_id(&app, "App::panel-view")
            .next()
            .expect("the panel's view");
        (
            v.absolute_position().y,
            v.absolute_position().y + v.size().height,
        )
    };
    // DETAIL's header in the view, under the open LIGHT.
    let (at, size) = crate::testing::header(&app, "DetailSection");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    for _ in 0..6 {
        settle(&app);
    }
    assert!(!app.get_collapsed_detail() && app.get_collapsed_light());
    let header = crate::testing::section_part(&app, "DetailSection", "Section::row")
        .expect("DETAIL's header in the view, the only part the panel builds");
    let (top, bottom) = view();
    let y = header.absolute_position().y;
    assert!(
        y >= top && y + header.size().height <= bottom,
        "DETAIL's header at {y}, the view {top}..{bottom}"
    );
}

/// The wheel during an opening's follow wins: the section is let
/// go of, not pulled back into view against it.
#[test]
fn the_wheel_lets_go_of_a_section_being_brought_into_view() {
    use crate::testing::{click, settle};
    use slint::platform::WindowEvent;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 640.0));
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_one_section(true);
    settle(&app);
    app.set_collapsed_light(false);
    settle(&app);
    let (at, size) = crate::testing::header(&app, "DetailSection");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    // A frame of the folds, then the wheel up to the top.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    slint::platform::update_timers_and_animations();
    for _ in 0..20 {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(at.x + 40.0, at.y),
            delta_x: 0.0,
            delta_y: 120.0,
        });
    }
    assert_eq!(app.get_panel_scroll(), 0.0, "the wheel took it to the top");
    for _ in 0..6 {
        settle(&app);
    }
    assert_eq!(app.get_panel_scroll(), 0.0, "and it stays there");
}

/// Each mosaic's six methods take three rows of two, alike on Bayer and
/// X-Trans, each shown by the name presets and the command line use;
/// a resting menu's one stays on one line.
#[test]
fn the_demosaics_take_three_rows_of_two() {
    use crate::panel::browser::OpenMosaic;
    use greycard_core::raw::Mosaic;
    let app = window(1);
    show_demosaic(OpenMosaic::Known(Mosaic::XTrans), Demosaic::default(), &app);
    assert_eq!(app.get_demosaics_per_row(), 2);
    let shown: Vec<String> = app.get_demosaics().iter().map(|s| s.to_string()).collect();
    assert_eq!(
        shown,
        [
            "markesteijn-3-bilinear",
            "markesteijn-3",
            "markesteijn-1",
            "mimizan-bilinear",
            "mimizan",
            "bilinear"
        ]
    );
    assert_eq!(app.get_demosaic(), "markesteijn-3-bilinear");
    show_demosaic(OpenMosaic::Known(Mosaic::Bayer), Demosaic::default(), &app);
    let shown: Vec<String> = app.get_demosaics().iter().map(|s| s.to_string()).collect();
    assert_eq!(
        shown,
        ["amaze-vng4", "rcd-vng4", "amaze", "rcd", "vng4", "bilinear"]
    );
    assert_eq!(app.get_demosaics_per_row(), 2);
    assert_eq!(app.get_demosaic(), "amaze-vng4");
    show_demosaic(OpenMosaic::Unknown, Demosaic::Markesteijn3Bilinear, &app);
    assert_eq!(app.get_demosaics_per_row(), 0);
    show_demosaic(
        OpenMosaic::Known(Mosaic::OtherRgb),
        Demosaic::default(),
        &app,
    );
    assert_eq!(app.get_demosaics().row_count(), 1);
    assert_eq!(app.get_demosaics_per_row(), 0);
}

/// The Bayer and X-Trans menus, their names drawn in the panel's font,
/// lie in three rows of two, in the menu's order, and fit the panel at
/// its narrowest and widest with room to spare: no option runs past the
/// panel's view, and each row's names at their own width take at most
/// 90% of the row, so a font a tenth wider still fits.
#[test]
fn the_demosaics_fit_the_panel_with_room() {
    use crate::panel::browser::OpenMosaic;
    use greycard_core::raw::Mosaic;
    use i_slint_backend_testing::ElementHandle;
    crate::testing::drawing_backend();
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let _st = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    app.set_collapsed_demosaic(false);
    app.set_raw_input(true);
    // The options drawn for `names`, in the menu's order.
    let drawn = |names: &[String]| -> Vec<ElementHandle> {
        let mut found: Vec<_> = ElementHandle::find_by_element_id(&app, "Segmented::seg")
            .filter(|e| {
                e.accessible_label()
                    .is_some_and(|l| names.contains(&l.to_string()))
            })
            .collect();
        found.sort_by(|a, b| {
            let at = |e: &ElementHandle| (e.absolute_position().y, e.absolute_position().x);
            at(a).partial_cmp(&at(b)).unwrap()
        });
        found
    };
    for mosaic in [Mosaic::Bayer, Mosaic::XTrans] {
        for width in [280.0, 334.0] {
            app.set_right_size(width);
            show_demosaic(OpenMosaic::Known(mosaic), Demosaic::default(), &app);
            crate::testing::settle(&app);
            let names: Vec<String> = app.get_demosaics().iter().map(|s| s.to_string()).collect();
            let per = match app.get_demosaics_per_row() {
                0 => names.len(),
                n => n as usize,
            };
            let view = ElementHandle::find_by_element_id(&app, "App::panel-view")
                .next()
                .expect("the panel's view");
            let right = view.absolute_position().x + view.size().width;
            let options = drawn(&names);
            assert_eq!(
                options.len(),
                names.len(),
                "{mosaic:?}: every method drawn at {width}"
            );
            // Three rows, each the menu's next two, top to bottom.
            let mut rows: Vec<Vec<String>> = Vec::new();
            let mut last_y = f32::NAN;
            for e in &options {
                let y = e.absolute_position().y;
                if (y - last_y).abs() > 0.5 || last_y.is_nan() {
                    rows.push(Vec::new());
                    last_y = y;
                }
                let label = e.accessible_label().unwrap_or_default().to_string();
                rows.last_mut().unwrap().push(label);
            }
            let want: Vec<Vec<String>> = names.chunks(2).map(|r| r.to_vec()).collect();
            assert_eq!(rows, want, "{mosaic:?} at {width}: three rows of two");
            for e in &options {
                let end = e.absolute_position().x + e.size().width;
                assert!(
                    end <= right + 0.5,
                    "{:?} ends at {end}, past the panel's {right}, at {width}",
                    e.accessible_label()
                );
            }
            // Each row as laid out spans the menu's width; its options
            // at their own width are what a row of them alone, past a
            // name too long for any row, gives each: the least.
            let spans: Vec<f32> = options
                .chunks(per)
                .map(|row| {
                    let (first, last) = (&row[0], &row[row.len() - 1]);
                    last.absolute_position().x + last.size().width - first.absolute_position().x
                })
                .collect();
            for (row, span) in names.chunks(per).zip(spans) {
                let mut alone: Vec<slint::SharedString> =
                    row.iter().map(|n| n.as_str().into()).collect();
                alone.push("w".repeat(120).into());
                app.set_demosaics(slint::ModelRc::new(slint::VecModel::from(alone)));
                app.set_demosaics_per_row(0);
                crate::testing::settle(&app);
                let least: f32 = drawn(row).iter().map(|e| e.size().width + 2.0).sum::<f32>() - 2.0;
                assert!(
                    least <= 0.9 * span,
                    "{mosaic:?} at {width}: {row:?} want {least} of the row's {span}, \
                     over 90%"
                );
            }
        }
    }
}

/// The DEMOSAIC menu lists the open raw's mosaic's methods and
/// selects what its develop runs; read back untouched it keeps the
/// stored choice; a pick through the window's callback is stored,
/// the method already shown included; while the mosaic is not
/// known the menu rests and offers no other mosaic's methods.
#[test]
fn the_demosaic_menu_follows_the_open_raw_s_mosaic() {
    use crate::panel::browser::OpenMosaic;
    use greycard_core::raw::Mosaic;
    let app = window(1);
    let names =
        |app: &App| -> Vec<String> { app.get_demosaics().iter().map(|s| s.to_string()).collect() };
    show_demosaic(OpenMosaic::Known(Mosaic::XTrans), Demosaic::Amaze, &app);
    assert_eq!(
        names(&app),
        [
            "markesteijn-3-bilinear",
            "markesteijn-3",
            "markesteijn-1",
            "mimizan-bilinear",
            "mimizan",
            "bilinear"
        ]
    );
    assert_eq!(app.get_demosaic(), "markesteijn-3-bilinear");
    assert_eq!(app.get_demosaic_hint(), "");
    // Opening, or another slider: the stored choice stays.
    assert_eq!(read_demosaic(&app), Demosaic::Amaze);
    // A click on the method already shown stores it.
    app.invoke_demosaic_picked("markesteijn-3-bilinear".into());
    assert_eq!(read_demosaic(&app), Demosaic::Markesteijn3Bilinear);
    // One, then three: three.
    app.invoke_demosaic_picked("markesteijn-1".into());
    app.invoke_demosaic_picked("markesteijn-3".into());
    assert_eq!(read_demosaic(&app), Demosaic::Markesteijn3);

    // A frame opening whose mosaic is not known yet: no Bayer list
    // to click, the stored choice as it is, and why.
    show_demosaic(OpenMosaic::Unknown, Demosaic::Markesteijn1, &app);
    assert_eq!(names(&app), ["markesteijn-1"]);
    assert_eq!(app.get_demosaic(), "markesteijn-1");
    assert_eq!(app.get_demosaic_hint(), "reading the raw");
    assert_eq!(read_demosaic(&app), Demosaic::Markesteijn1);

    // A raw that is no mosaic says so for good, not "reading".
    show_demosaic(OpenMosaic::NotMosaic, Demosaic::Markesteijn1, &app);
    assert_eq!(app.get_demosaic_hint(), "not a mosaic");

    show_demosaic(
        OpenMosaic::Known(Mosaic::Bayer),
        Demosaic::Markesteijn1,
        &app,
    );
    assert_eq!(names(&app).len(), 6);
    assert_eq!(names(&app)[0], "amaze-vng4");
    assert_eq!(app.get_demosaic(), "amaze-vng4");
    assert_eq!(read_demosaic(&app), Demosaic::Markesteijn1);
    app.invoke_demosaic_picked("rcd".into());
    assert_eq!(read_demosaic(&app), Demosaic::Rcd);
}

/// The Demosaic section's hot pixel choice shows what the edit holds
/// and reads back as it shows, each of off, normal and aggressive.
#[test]
fn the_hot_pixel_choice_goes_through_the_panel() {
    use greycard_edit::HotPixels;
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let base = state.borrow().develop.edit.clone();
    assert_eq!(base.hot_pixels, HotPixels::Normal);
    for choice in HotPixels::ALL.iter().copied() {
        let mut edit = base.clone();
        edit.hot_pixels = choice;
        show_edit(&state.borrow(), &edit, &app, Some(0));
        assert_eq!(app.get_hot_pixels(), choice.name());
        assert_eq!(read_edit(&app, &base, Some(0)).hot_pixels, choice);
    }
    // A name this build does not know reads as the default.
    app.set_hot_pixels("fierce".into());
    assert_eq!(
        read_edit(&app, &base, Some(0)).hot_pixels,
        HotPixels::Normal
    );
}

/// The defringe's dropper needs the fringes on screen to aim at,
/// so while it is out the picture is developed with the pass off.
/// The edit itself is not touched: the sidecar still says the
/// defringe is on, and every other dropper leaves the develop
/// alone.
#[test]
fn the_defringe_dropper_takes_the_pass_off_the_picture() {
    let app = window(1);
    let mut edit = Edit::default();
    edit.lens.defringe = true;
    edit.lens.defringe_radius = 3.0;

    assert!(app.get_picking().is_empty());
    assert!(edit_to_develop(&app, &edit).lens.defringe);

    app.set_picking("Defringe".into());
    let shown = edit_to_develop(&app, &edit);
    assert!(!shown.lens.defringe, "the pass is off while picking");
    assert!(shown.lens.defringe().is_none());
    // Only the defringe: the rest of the edit goes as it is, and
    // what is saved still has the pass on.
    assert_eq!(shown.lens.defringe_radius, 3.0);
    assert_eq!(
        greycard_edit::Lens {
            defringe: true,
            ..shown.lens
        },
        edit.lens
    );
    assert!(edit.lens.defringe, "the edit itself is untouched");

    // Nor is a film's print its input: Film is off with it.
    let mut printed = edit.clone();
    printed.film.enabled = true;
    assert!(!edit_to_develop(&app, &printed).film.enabled);

    // Another dropper changes nothing about the develop.
    app.set_picking("White".into());
    assert!(edit_to_develop(&app, &edit).lens.defringe);
    // And putting it down puts the pass back.
    app.set_picking("".into());
    assert!(edit_to_develop(&app, &edit).lens.defringe);
}

/// A mouse wheel's click is one step of the slider, whatever the
/// platform makes a click in pixels. Slint hands the window 60 a
/// click, and a slider counting 40-pixel notches made the clicks
/// alternate one step and two. A touchpad's small deltas still add
/// up to a step.
#[test]
fn a_wheel_click_on_a_slider_is_one_step() {
    use crate::testing;
    use slint::platform::WindowEvent;

    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = testing::state_for(&app, testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    app.set_exposure(0.0);
    let center = testing::track_middle(&app, "LightSection::exposure");
    // A click on the slider focuses it, so the wheel is its own.
    testing::click(&app, center.0, center.1);
    let scroll = |delta_y: f32| {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(center.0, center.1),
            delta_x: 0.0,
            delta_y,
        });
    };
    let exposure = || (app.get_exposure() * 100.0).round() / 100.0;

    for (i, want) in [0.05, 0.10, 0.15, 0.20].into_iter().enumerate() {
        scroll(60.0);
        assert_eq!(exposure(), want, "click {}", i + 1);
    }
    scroll(-60.0);
    assert_eq!(exposure(), 0.15, "a click back is one step back");
    // A platform giving a smaller click, still one step each.
    scroll(45.0);
    scroll(45.0);
    assert_eq!(exposure(), 0.25);
    // A touchpad's deltas add up: two of 15 are nothing, the third
    // is the step, and the remainder does not carry.
    scroll(15.0);
    scroll(15.0);
    assert_eq!(exposure(), 0.25);
    scroll(15.0);
    assert_eq!(exposure(), 0.30);
    scroll(15.0);
    assert_eq!(exposure(), 0.30);
}

/// A Mac turns a wheel's vertical scroll with Shift held into a
/// sideways one of the same sign: a sideways delta under Shift
/// reads as the vertical it was, and without Shift a move right
/// (content leftward, a negative delta) is an up.
#[test]
fn shift_with_a_sideways_wheel_reads_as_the_vertical_it_was() {
    use crate::testing;
    use slint::platform::{Key, WindowEvent};

    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = testing::state_for(&app, testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    app.set_exposure(0.0);
    let center = testing::track_middle(&app, "LightSection::exposure");
    testing::click(&app, center.0, center.1);
    let sideways = |delta_x: f32| {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(center.0, center.1),
            delta_x,
            delta_y: 0.0,
        });
    };
    let shift = |down: bool| {
        let text = Key::Shift.into();
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    let exposure = || (app.get_exposure() * 100.0).round() / 100.0;

    shift(true);
    sideways(60.0);
    assert_eq!(
        exposure(),
        0.05,
        "Shift and a wheel up, turned rightward, is an up"
    );
    sideways(-60.0);
    assert_eq!(
        exposure(),
        0.0,
        "Shift and a wheel down, turned leftward, is a down"
    );
    shift(false);
    sideways(-60.0);
    assert_eq!(
        exposure(),
        0.05,
        "a move right, the content leftward, is an up"
    );
}

#[test]
fn natural_scrolling_moves_a_slider_the_way_the_fingers_went() {
    use crate::testing;
    use slint::platform::{Key, WindowEvent};

    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = testing::state_for(&app, testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    app.set_exposure(0.0);
    let center = testing::track_middle(&app, "LightSection::exposure");
    testing::click(&app, center.0, center.1);
    let vertical = |delta_y: f32| {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(center.0, center.1),
            delta_x: 0.0,
            delta_y,
        });
    };
    let exposure = || (app.get_exposure() * 100.0).round() / 100.0;

    vertical(60.0);
    assert_eq!(exposure(), 0.05, "a wheel up is an up");
    vertical(-60.0);
    assert_eq!(exposure(), 0.0, "a wheel down is a down");
    app.global::<crate::SliderKeys>().set_natural(true);
    vertical(-60.0);
    assert_eq!(
        exposure(),
        0.05,
        "a swipe up, come as a scroll down, is an up"
    );
    vertical(60.0);
    assert_eq!(
        exposure(),
        0.0,
        "a swipe down, come as a scroll up, is a down"
    );
    let sideways = |delta_x: f32| {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(center.0, center.1),
            delta_x,
            delta_y: 0.0,
        });
    };
    let shift = |down: bool| {
        let text = Key::Shift.into();
        app.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    shift(true);
    sideways(-60.0);
    assert_eq!(
        exposure(),
        0.05,
        "Shift and a wheel up, turned leftward, is an up"
    );
    sideways(60.0);
    assert_eq!(
        exposure(),
        0.0,
        "Shift and a wheel down, turned rightward, is a down"
    );
    shift(false);
    sideways(60.0);
    assert_eq!(
        exposure(),
        0.05,
        "a swipe right, the content rightward, is an up"
    );
    sideways(-60.0);
    assert_eq!(exposure(), 0.0, "a swipe left is a down");
}

/// FOLDERS keeps a fold for each view: folded in the Library, it
/// is open in the Loupe as it was left there, and folded again
/// back in the Library. A click on the header moves the fold; a
/// view's fold lands at once.
#[test]
fn the_folders_section_keeps_a_fold_for_each_view() {
    use crate::testing::{click, press, settle};
    use i_slint_backend_testing::ElementHandle;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    app.set_folder_tree_shown(true);
    let height = || {
        ElementHandle::find_by_element_id(&app, "App::folders-section")
            .next()
            .expect("FOLDERS in the left pane")
            .size()
            .height
    };
    // One frame of a fold's 120 ms, then the rest of it.
    let frame = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
    };
    let rest = || {
        settle(&app);
        settle(&app);
    };
    press(&app, "G");
    settle(&app);
    assert!(app.get_grid_open());
    assert!(!app.get_collapsed_folders());
    let header = crate::testing::section_part(&app, "FoldersSection", "Section::row")
        .expect("FOLDERS in the left pane");
    let (at, size) = (header.absolute_position(), header.size());
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    frame();
    let moving = height();
    rest();
    assert!(app.get_collapsed_folders(), "folded in the Library");
    assert!(moving > height(), "a click's fold moves");

    // Develop draws no FOLDERS, and still keeps a fold of its own.
    press(&app, "G");
    rest();
    assert!(!app.get_grid_open());
    assert!(!app.get_collapsed_folders(), "open in the Loupe");
    assert_eq!(
        read_folds(&app)
            .iter()
            .filter(|f| f.starts_with("folders"))
            .collect::<Vec<_>>(),
        ["folders-library"]
    );

    press(&app, "G");
    frame();
    let landed = height();
    rest();
    assert!(app.get_grid_open());
    assert!(app.get_collapsed_folders(), "folded again in the Library");
    assert_eq!(landed, height(), "a view's fold lands at once");
}

/// Both folds go to the settings and come back, whichever view is
/// on screen; a file from before them, with FOLDERS's one fold,
/// folds it in both views.
#[test]
fn the_folders_folds_round_trip_through_the_settings() {
    use crate::testing::settle;
    let folders = |app: &App| -> Vec<String> {
        read_folds(app)
            .into_iter()
            .filter(|f| f.starts_with("folders"))
            .collect()
    };
    let app = window(3);
    for grid in [false, true] {
        app.set_grid_open(grid);
        settle(&app);
        for (library, loupe) in [(true, false), (false, true), (true, true), (false, false)] {
            let mut saved = Vec::new();
            if library {
                saved.push("folders-library".to_string());
            }
            if loupe {
                saved.push("folders-loupe".to_string());
            }
            show_folds(&app, &saved, &[]);
            assert_eq!(folders(&app), saved, "grid {grid}");
            assert_eq!(
                app.get_collapsed_folders(),
                if grid { library } else { loupe }
            );
            // Through a switch and back, still the same.
            app.set_grid_open(!grid);
            settle(&app);
            assert_eq!(
                app.get_collapsed_folders(),
                if grid { loupe } else { library }
            );
            assert_eq!(folders(&app), saved, "grid {grid}, switched");
            app.set_grid_open(grid);
            settle(&app);
        }
    }
    show_folds(&app, &["folders".to_string()], &[]);
    assert_eq!(folders(&app), ["folders-library", "folders-loupe"]);
    show_folds(&app, &[], &[]);
    assert!(folders(&app).is_empty());
    show_folds(&app, &["geometry".into()], &[]);
    assert!(
        app.get_collapsed_crop() && app.get_collapsed_rotate() && app.get_collapsed_perspective(),
        "GEOMETRY's fold folds its three"
    );
    // EFFECTS, before it was BLOOM, HALATION, and DIFFUSION: its fold
    // folds the three, and they open with it open.
    show_folds(&app, &["effects".into()], &[]);
    assert!(
        app.get_collapsed_bloom() && app.get_collapsed_halation() && app.get_collapsed_diffusion(),
        "EFFECTS's fold folds its three"
    );
    show_folds(&app, &[], &[]);
    assert!(
        !app.get_collapsed_bloom()
            && !app.get_collapsed_halation()
            && !app.get_collapsed_diffusion()
    );
    // One of them saved by name is its own fold, the old name aside.
    show_folds(&app, &["effects".into(), "halation".into()], &[]);
    assert!(!app.get_collapsed_bloom() && app.get_collapsed_halation());

    // Read between a switch and its handler, as the start's
    // baseline is: each view's fold is still its own.
    app.set_grid_open(false);
    settle(&app);
    show_folds(&app, &["folders-library".to_string()], &[]);
    app.set_grid_open(true);
    assert_eq!(folders(&app), ["folders-library"]);
    settle(&app);
    assert!(app.get_collapsed_folders());
    assert_eq!(folders(&app), ["folders-library"]);

    // NEGATIVE starts folded, and opening it sticks: remembered
    // unfolded, it stands open; folded again, it is back in the
    // folds and out of the unfolded.
    show_folds(&app, &[], &[]);
    assert!(app.get_collapsed_negative(), "negative starts folded");
    assert!(read_unfolded(&app).is_empty());
    app.set_collapsed_negative(false);
    assert_eq!(read_unfolded(&app), ["negative"]);
    show_folds(&app, &[], &read_unfolded(&app));
    assert!(!app.get_collapsed_negative(), "the opening sticks");
    app.set_collapsed_negative(true);
    assert!(read_unfolded(&app).is_empty());
    assert!(read_folds(&app).iter().any(|f| f == "negative"));
}

/// The panel at its sections' foot keeps to their reach when they
/// get shorter under it (sections folded, a mask deleted) or the
/// view gets taller (a taller window): never scrolled past their
/// foot with room left empty under it (issue 157).
#[test]
fn the_panel_keeps_to_its_sections_when_they_shrink_or_the_view_grows() {
    use crate::testing::{assert_panel_in_range, panel_to_end, settle};
    for (w, h) in [(1683.0, 1000.0), (1500.0, 800.0)] {
        let at = format!("{w}x{h}");
        let app = window(3);
        app.window().set_size(slint::LogicalSize::new(w, h));
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        for (_, _, set) in FOLDS {
            set(&app, false);
        }
        settle(&app);

        // A tall section folded.
        panel_to_end(&app);
        app.set_collapsed_light(true);
        assert_panel_in_range(&app, &format!("{at}: LIGHT folded"));
        // Every section folded.
        panel_to_end(&app);
        for (_, _, set) in FOLDS {
            set(&app, true);
        }
        assert_panel_in_range(&app, &format!("{at}: all folded"));
        for (_, _, set) in FOLDS {
            set(&app, false);
        }

        // A taller window.
        panel_to_end(&app);
        app.window().set_size(slint::LogicalSize::new(w, h + 400.0));
        assert_panel_in_range(&app, &format!("{at}: taller"));
        app.window().set_size(slint::LogicalSize::new(w, h));

        // A mask deleted, with three of them, from the Masks tab's foot.
        app.set_panel_tab("Masks".into());
        for _ in 0..3 {
            app.invoke_new_mask();
        }
        settle(&app);
        panel_to_end(&app);
        crate::testing::delete_mask(&app);
        assert_panel_in_range(&app, &format!("{at}: a mask deleted"));
        // Global chosen from a mask, from the foot.
        app.invoke_target_changed(1);
        settle(&app);
        panel_to_end(&app);
        app.invoke_target_changed(0);
        assert_panel_in_range(&app, &format!("{at}: Global chosen"));

        // A short tab after a long one starts at its top.
        app.set_panel_tab("Develop".into());
        settle(&app);
        panel_to_end(&app);
        app.set_panel_tab("Crop".into());
        assert_panel_in_range(&app, &format!("{at}: Crop after Develop"));
        drop(state);
    }
}

/// Shrinks one after another, several in one frame, and a view
/// grown twice, with no scroll between them: each keeps the panel
/// in its sections' reach.
#[test]
fn the_panel_keeps_to_its_sections_through_shrinks_in_a_row() {
    use crate::testing::{assert_panel_in_range, panel_to_end, settle};
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 800.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    for (_, _, set) in FOLDS {
        set(&app, false);
    }
    settle(&app);
    panel_to_end(&app);
    app.set_collapsed_light(true);
    assert_panel_in_range(&app, "first shrink");
    app.set_collapsed_color(true);
    assert_panel_in_range(&app, "second shrink");
    app.set_collapsed_curves(true);
    app.set_collapsed_mixer(true);
    app.set_collapsed_grading(true);
    assert_panel_in_range(&app, "three shrinks in one frame");
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1000.0));
    assert_panel_in_range(&app, "then taller");
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1300.0));
    assert_panel_in_range(&app, "then taller again");
}

/// One section open at a time, scrolled to the foot with LIGHT
/// open: a section below it opened by its header is brought into
/// view as LIGHT folds, though the panel, shorter, is pulled back
/// into its reach in the same frames.
#[test]
fn a_section_opened_at_the_foot_under_one_at_a_time_comes_into_view() {
    use crate::testing::{click, panel_scroll_and_end, panel_to_end, section_part, settle};
    use i_slint_backend_testing::ElementHandle;
    let mut missed = Vec::new();
    // The header that sits in the view at the foot, under LIGHT,
    // at each size: the one a click can reach there. (1014 tall, the
    // head's kept time line taken, is the panel 1000 was before it.)
    for (w, h, name) in [
        (1500.0, 800.0, "DetailSection"),
        (1683.0, 1014.0, "MixerSection"),
    ] {
        let app = window(3);
        app.window().set_size(slint::LogicalSize::new(w, h));
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        for (_, _, set) in FOLDS {
            set(&app, true);
        }
        app.set_collapsed_light(false);
        app.set_one_section(true);
        settle(&app);
        panel_to_end(&app);
        let view = ElementHandle::find_by_element_id(&app, "App::panel-view")
            .next()
            .expect("the panel's view");
        let (top, bottom) = (
            view.absolute_position().y,
            view.absolute_position().y + view.size().height,
        );
        let header = section_part(&app, name, "Section::row")
            .unwrap_or_else(|| panic!("{w}x{h}: {name}'s header"));
        let y = header.absolute_position().y + header.size().height / 2.0;
        assert!(
            y > top && y < bottom,
            "{w}x{h}: {name}'s header in the view at the foot, at {y} in {top}..{bottom}"
        );
        click(
            &app,
            header.absolute_position().x + header.size().width / 2.0,
            y,
        );
        for _ in 0..10 {
            settle(&app);
        }
        let (scroll, end) = panel_scroll_and_end(&app);
        let at =
            section_part(&app, name, "Section::row").map_or(f32::NAN, |h| h.absolute_position().y);
        if !(at >= top - 0.5 && at < bottom) {
            missed.push(format!(
                "{w}x{h} {name}: header at {at}, view {top}..{bottom}, scroll {scroll}, reach {end}"
            ));
        }
    }
    assert!(
        missed.is_empty(),
        "sections not brought into view: {missed:#?}"
    );
}

/// The right pane hidden (Tab, F8) at its sections' foot, the
/// sections folded meanwhile, then brought back: the pane, built
/// anew, keeps to what its sections now reach (issue 157, by way
/// of another photo with fewer masks).
#[test]
fn a_pane_hidden_and_back_keeps_to_its_sections() {
    use crate::testing::{assert_panel_in_range, panel_to_end, settle};
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 800.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    for (_, _, set) in FOLDS {
        set(&app, false);
    }
    settle(&app);
    panel_to_end(&app);
    app.set_right_hidden(true);
    settle(&app);
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    settle(&app);
    app.set_right_hidden(false);
    for _ in 0..5 {
        settle(&app);
    }
    assert_panel_in_range(&app, "the pane back after folds while hidden");
}

/// A scroll the sections still reach comes back with the pane
/// unchanged, at their foot and short of it.
#[test]
fn a_pane_hidden_and_back_keeps_a_scroll_in_reach() {
    use crate::testing::{panel_scroll_and_end, panel_to_end, settle};
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 800.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    for (_, _, set) in FOLDS {
        set(&app, false);
    }
    settle(&app);
    panel_to_end(&app);
    let (foot, _) = panel_scroll_and_end(&app);
    for kept in [foot, foot / 2.0] {
        app.set_panel_scroll(kept);
        settle(&app);
        app.set_right_hidden(true);
        settle(&app);
        app.set_right_hidden(false);
        for _ in 0..5 {
            settle(&app);
        }
        assert_eq!(app.get_panel_scroll(), kept, "the scroll kept");
    }
}

/// The right pane hidden and shown with only time between (the
/// lightbox and F8 set it from a timer, with no event to tear the
/// pane down first): the pane on its way out, squeezed for a frame,
/// is not kept in a reach it has only then, and the scroll comes
/// back exactly as it was, at the foot and short of it.
#[test]
fn a_pane_hidden_by_timers_alone_keeps_its_scroll() {
    use crate::testing::{panel_scroll_and_end, panel_to_end, settle};
    let step = |ms: u64| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    for (w, h) in [(1500.0, 800.0), (1683.0, 1000.0)] {
        for part in [1.0f32, 0.99, 0.5, 0.1] {
            let app = window(3);
            app.window().set_size(slint::LogicalSize::new(w, h));
            let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
            for (_, _, set) in FOLDS {
                set(&app, false);
            }
            settle(&app);
            panel_to_end(&app);
            let (foot, _) = panel_scroll_and_end(&app);
            let kept = (foot * part).round();
            app.set_panel_scroll(kept);
            settle(&app);
            app.set_right_hidden(true);
            step(16);
            assert_eq!(app.get_panel_scroll(), kept, "{w}x{h} {part}: hidden");
            app.set_right_hidden(false);
            for ms in [1, 1, 16, 16] {
                step(ms);
            }
            assert_eq!(app.get_panel_scroll(), kept, "{w}x{h} {part}: shown");
            let (now, _) = panel_scroll_and_end(&app);
            assert_eq!(now, kept, "{w}x{h} {part}: laid out");
        }
    }
}

/// The pane shown and its look made with no event and no read of
/// the window between: the content is laid out by then, and the
/// foot is kept.
#[test]
fn a_pane_rebuilt_by_timers_alone_keeps_its_foot() {
    use crate::testing::{panel_scroll_and_end, panel_to_end, settle};
    let step = |ms: u64| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 800.0));
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    for (_, _, set) in FOLDS {
        set(&app, false);
    }
    settle(&app);
    panel_to_end(&app);
    let (foot, _) = panel_scroll_and_end(&app);
    app.set_right_hidden(true);
    step(20);
    app.set_right_hidden(false);
    for ms in [1, 1, 1, 20, 20] {
        step(ms);
    }
    let (now, _) = panel_scroll_and_end(&app);
    assert_eq!(now, foot, "kept with timers alone");
}

/// Into the lightbox and back out, the grid open before and after:
/// the right pane's scroll is where it was, at the foot and short
/// of it.
#[test]
fn the_lightbox_in_and_out_keeps_the_panels_scroll() {
    use crate::testing::{panel_scroll_and_end, panel_to_end, settle};
    let step = |ms: u64| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    for (w, h) in [(1500.0, 800.0), (1683.0, 1000.0)] {
        for part in [1.0f32, 0.99, 0.5, 0.1] {
            let app = window(3);
            app.window().set_size(slint::LogicalSize::new(w, h));
            let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
            crate::panes::set_library_right_away(&app, false);
            app.set_grid_open(true);
            for (_, _, set) in FOLDS {
                set(&app, false);
            }
            settle(&app);
            panel_to_end(&app);
            let (foot, _) = panel_scroll_and_end(&app);
            let kept = (foot * part).round();
            app.set_panel_scroll(kept);
            settle(&app);
            app.invoke_lightbox_enter();
            step(16);
            app.invoke_lightbox_leave();
            for ms in [1, 1, 16, 16] {
                step(ms);
            }
            let (now, _) = panel_scroll_and_end(&app);
            assert_eq!(now, kept, "{w}x{h} {part}: back from the lightbox");
        }
    }
}

/// A frame whose masks wait on a shape nothing can measure (§724) opens
/// read-only: a slider moved on it goes back to the state's value, the
/// panel holds the state, and no step is recorded.
#[test]
fn a_slider_moved_on_a_frame_that_waits_goes_back() {
    use crate::testing;
    use slint::platform::WindowEvent;

    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = testing::state_for(&app, testing::folder(1));
    state.borrow_mut().sidecars[0] = testing::waiting_sidecar();
    let steps = state.borrow().sidecars[0].history.len();
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    let center = testing::track_middle(&app, "LightSection::exposure");
    testing::click(&app, center.0, center.1);
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(center.0, center.1),
        delta_x: 0.0,
        delta_y: 60.0,
    });
    assert_eq!(app.get_exposure(), 0.0, "the slider went back");
    let st = state.borrow();
    assert_eq!(
        st.develop.edit,
        st.sidecars[0].current().clone(),
        "the panel holds the state"
    );
    assert_eq!(st.sidecars[0].history.len(), steps, "no step");
}

/// The open frame's wait cleared by another path than its own develop
/// (an export, a copy, a merge measured it): when its develop lands the
/// panel takes the state as measured, unmarked, and a slider moved after
/// is recorded.
#[test]
fn a_frame_measured_while_open_takes_changes_again() {
    use crate::testing;

    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = testing::state_for(&app, testing::folder(1));
    crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
    state.borrow_mut().sidecars[0] = testing::waiting_sidecar();
    app.invoke_select(0);
    assert!(
        state.borrow().develop.edit.unturned,
        "the panel's copy waits"
    );
    // Measured elsewhere: the frame 1.5 wide before its quarter turn.
    state.borrow_mut().sidecars[0].frame_known(1.0 / 1.5);
    assert!(!state.borrow().sidecars[0].current_waits());
    testing::land_develop(
        &app,
        &state,
        crate::worker::LearnedReport::Off,
        crate::worker::FillReport::default(),
    );
    crate::panel::startup::land_pending(&mut state.borrow_mut(), &app);
    {
        let st = state.borrow();
        assert!(!st.develop.edit.unturned, "the panel unmarked");
        assert_eq!(st.develop.edit, st.sidecars[0].current().clone());
    }
    let steps = state.borrow().sidecars[0].history.len();
    app.set_exposure(0.8);
    {
        let mut st = state.borrow_mut();
        let edit = read_edit(&app, &st.develop.edit, st.develop.target);
        save_edit(&mut st, edit);
    }
    let st = state.borrow();
    assert_eq!(st.sidecars[0].history.len(), steps + 1, "the move recorded");
    assert_eq!(st.sidecars[0].current().light.exposure, 0.8);
    drop(st);
    crate::WORKER.with(|w| *w.borrow_mut() = None);
}

/// A frame whose masks wait on its shape is measured by its raw's header
/// when it is next in hand, never by a picture of it (§724): its 16:9
/// thumbnail does not say the 3:2 frame's shape. While its raw will not
/// say, a change is refused and the read-only line said; once the raw
/// says, the frame is measured on the first ask, and the line comes
/// down.
#[test]
fn a_waiting_frame_is_measured_by_its_header_not_its_thumbnail() {
    use crate::testing;

    let dir = std::env::temp_dir().join(format!("greycard-shape-header-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("IMG_0000.tif");
    // Not readable yet: its volume, say, not back.
    std::fs::write(&raw, b"not yet").unwrap();
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = testing::state_for(&app, vec![raw.clone()]);
    {
        let mut st = state.borrow_mut();
        st.sidecars[0] = testing::waiting_sidecar();
        st.views.thumb_base[0] = Some((16, 9, vec![0; 16 * 9 * 3]));
        // The panel holds the waiting copy, and a change was refused.
        st.current = Some(0);
        st.develop.edit = st.sidecars[0].current().clone();
        app.set_exposure(0.8);
        assert!(refused_waiting(&mut st, &app));
    }
    let words = "Read-only: IMG_0000.tif's masks cannot be placed until its raw is reachable";
    assert_eq!(app.get_status().as_str(), words);
    assert_eq!(app.get_exposure(), 0.0, "the slider went back");
    // The raw reachable: 1.5 wide for each unit of its height, as the
    // sidecar was turned by.
    greycard_library::fixture::write_frame_of(
        &raw,
        &greycard_library::fixture::R5,
        6,
        4,
        &[0; 6 * 4 * 3],
    );
    // The frame back in hand: measured by its header, on the first ask.
    let waits = crate::panel::browser::waits_on_shape(&mut state.borrow_mut(), &app, 0, "x");
    assert!(!waits, "measurable, so it does not wait");
    let st = state.borrow();
    assert_eq!(
        st.sidecars[0].shape,
        greycard_edit::Measured::new(1, 1.0 / 1.5),
        "the header's 3:2 turned, not the thumbnail's 16:9"
    );
    assert_eq!(app.get_status().as_str(), "", "the read-only line is down");
    drop(st);
    testing::remove_scratch(state, &dir);
}

/// The Crop tab's sections, with every section open by default: under
/// One section open at a time the tab comes up with one of them open,
/// and a header opened folds the other two, as on Develop.
#[test]
fn crops_sections_fold_under_one_section_open() {
    const CROP: [&str; 3] = ["crop", "rotate", "perspective"];
    let crop_open = |app: &App| -> Vec<&str> {
        open_folds(app)
            .into_iter()
            .filter(|f| CROP.contains(f))
            .collect()
    };
    let (app, _state, _worker) = one_open_window(false, Vec::new());
    for (_, _, set) in FOLDS {
        set(&app, false);
    }
    app.set_one_section(true);
    crate::testing::settle(&app);
    show_tab(&app, "Crop");
    assert_eq!(crop_open(&app).len(), 1, "{:?}", crop_open(&app));
    for (header, open) in [
        ("CropSection", "crop"),
        ("RotateSection", "rotate"),
        ("PerspectiveSection", "perspective"),
    ] {
        if crop_open(&app) == [open] {
            click_header(&app, header);
            assert!(crop_open(&app).is_empty(), "{header} folded alone");
        }
        click_header(&app, header);
        assert_eq!(crop_open(&app), [open], "{header} opened alone");
    }
}

/// The panel at rest on frame 0's Develop tab of a folder of `n`, the
/// worker kept, and a pause past the rest that fires the save's timer.
fn held_setup(n: usize) -> (App, Rc<Shared>, Rc<crate::worker::Worker>, impl Fn()) {
    let app = window(n);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(n));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    let rest = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(SAVE_MS + 100));
        slint::platform::update_timers_and_animations();
    };
    rest();
    (app, state, worker, rest)
}

/// Exposure pressed and dragged a little, and still held: where it was
/// pressed.
fn hold_exposure(app: &App) -> (f32, f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (x, y) = crate::testing::track_middle(app, "LightSection::exposure");
    let at = |x: f32| slint::LogicalPosition::new(x, y);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(x),
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(x + 30.0),
    });
    assert!(app.get_exposure() > 0.0, "the drag moved Exposure");
    assert!(app.global::<crate::SliderHold>().get_held());
    (x, y)
}

/// A drag of Exposure with a pause past the rest along it, then a
/// release: no step at the pause, none at the release itself, and the
/// drag's one step once the rest after the release has passed, where
/// the slider was let go.
#[test]
fn a_slider_held_still_mid_drag_records_one_step() {
    use slint::platform::{PointerEventButton, WindowEvent};

    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    let before = states();
    let (x, y) = hold_exposure(&app);
    rest();
    assert_eq!(states(), before, "nothing at a pause while held");
    let at = slint::LogicalPosition::new(x + 60.0, y);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Left,
    });
    assert!(!app.global::<crate::SliderHold>().get_held());
    assert_eq!(states(), before, "nothing at the release itself");
    rest();
    assert_eq!(states(), before + 1, "the drag's one step after the rest");
    let kept = state.borrow().sidecars[0].current().look().light.exposure;
    assert_eq!(kept, app.get_exposure(), "the step is where it was let go");
}

/// A double-click on Exposure's track away from the handle: the first
/// press jumps the value, the double-click resets it, and the two are
/// one step, as they were before a release counted.
#[test]
fn a_double_click_on_a_slider_s_track_is_one_step() {
    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    // Exposure off its default first, so the reset is a change.
    let (x, y) = crate::testing::track_middle(&app, "LightSection::exposure");
    crate::testing::drag(&app, &[(x, y), (x + 10.0, y), (x + 60.0, y)]);
    rest();
    assert!(app.get_exposure() > 0.0, "the drag moved Exposure");
    let before = states();
    // Looked up again: the drag's step may have moved the panel.
    let (x, y) = crate::testing::track_middle(&app, "LightSection::exposure");
    crate::testing::click(&app, x - 60.0, y);
    crate::testing::click(&app, x - 60.0, y);
    assert_eq!(app.get_exposure(), 0.0, "the double-click reset Exposure");
    rest();
    assert_eq!(states(), before + 1, "the jump and the reset are one step");
    let kept = state.borrow().sidecars[0].current().look().light.exposure;
    assert_eq!(kept, 0.0);
}

/// Exposure held mid-drag as the tab switches (a tool's key pressed
/// over the drag): the slider has gone with its tab, so the hold ends
/// with it, and the drag is recorded after the rest, not held over
/// until the next slider's press.
#[test]
fn a_slider_s_hold_ends_with_its_tab() {
    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    let before = states();
    hold_exposure(&app);
    app.set_panel_tab("Crop".into());
    app.invoke_tab_changed("Crop".into());
    assert!(
        !app.global::<crate::SliderHold>().get_held(),
        "the hold ended with the tab"
    );
    rest();
    assert_eq!(states(), before + 1, "the drag recorded after the rest");
}

/// Exposure held mid-drag as the frame changes: the hold was the last
/// frame's, and ends with it; that frame keeps the drag as its step.
#[test]
fn a_slider_s_hold_ends_with_its_frame() {
    let (app, state, _worker, rest) = held_setup(2);
    let states = |i: usize| state.borrow().sidecars[i].states();
    let before = states(0);
    hold_exposure(&app);
    app.invoke_select(1);
    assert!(
        !app.global::<crate::SliderHold>().get_held(),
        "the hold ended with the frame"
    );
    rest();
    assert_eq!(states(0), before + 1, "the last frame kept the drag");
}

/// A slider ends its own hold at Slint's release of the left button; the
/// window's hook (`side_buttons`), once Slint has had that release, ends
/// only a hold whose slider is gone, as one under a sheet closed
/// mid-drag is. Here no slider hears it: the hook ends the hold, and the
/// drag is one step after the rest. Were the slider's release to come
/// later all the same, it finds no hold and starts no rest of its own.
#[test]
fn the_window_s_release_ends_a_hold_its_slider_never_hears() {
    use slint::platform::{PointerEventButton, WindowEvent as SlintEvent};
    use slint::winit_030::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    let before = states();
    let (x, y) = hold_exposure(&app);
    let release = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Released,
        button: MouseButton::Left,
    };
    crate::panel::side_buttons::SideButtons::default().event(&app, &release);
    wait(1);
    assert!(
        !app.global::<crate::SliderHold>().get_held(),
        "the window's release ended the hold"
    );
    rest();
    assert_eq!(states(), before + 1, "the drag's one step after the rest");
    // The slider's own release, late: no second hold to end.
    let released = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = released.clone();
    app.global::<crate::SliderHold>()
        .on_released(move || count.set(count.get() + 1));
    app.window().dispatch_event(SlintEvent::PointerReleased {
        position: slint::LogicalPosition::new(x + 30.0, y),
        button: PointerEventButton::Left,
    });
    assert_eq!(released.get(), 0, "the slider released nothing again");
    rest();
    assert_eq!(states(), before + 1);
}

const CLARITY: &str = "DetailSection::clarity-slider";

/// A develop slider of frame 0 under the pointer, and the worker's
/// answers given by hand.
struct Held {
    app: App,
    state: Rc<Shared>,
    /// Where it was pressed.
    at: (f32, f32),
}

impl Held {
    /// The slider `id` pressed at its track's middle, frame 0's open
    /// landed.
    fn press(app: App, state: &Rc<Shared>, id: &str) -> Self {
        use slint::platform::{PointerEventButton, WindowEvent};
        let open = state.borrow().develop.generation;
        answer(&app, open, false);
        let at = crate::testing::track_middle(&app, id);
        let position = slint::LogicalPosition::new(at.0, at.1);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        assert!(app.global::<crate::SliderHold>().get_held());
        Self {
            app,
            state: state.clone(),
            at,
        }
    }

    /// The develop of the press landed, where it was off the handle and
    /// moved it there.
    fn press_answered(&self) {
        if in_flight(&self.state.borrow()) {
            answer(&self.app, self.generation(), false);
        }
    }

    /// The pointer moved to `by` from the press.
    fn to(&self, by: f32) {
        let position = slint::LogicalPosition::new(self.at.0 + by, self.at.1);
        self.app
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
    }

    fn release(&self, by: f32) {
        self.app
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position: slint::LogicalPosition::new(self.at.0 + by, self.at.1),
                button: slint::platform::PointerEventButton::Left,
            });
        assert!(!self.app.global::<crate::SliderHold>().get_held());
    }

    fn generation(&self) -> u64 {
        self.state.borrow().develop.generation
    }

    /// The newest develop is of the panel's Clarity, with no move and no
    /// rest still to come after it.
    fn developing_the_panel(&self) {
        let st = self.state.borrow();
        assert_eq!(
            st.develop.edit.detail.clarity,
            self.app.get_detail_clarity()
        );
        assert_eq!(st.develop.live, Some((st.develop.generation, false)));
        assert!(!st.develop.debounce.running());
    }
}

/// The develop of `generation` landed, its settle to come or not.
fn answer(app: &App, generation: u64, settles: bool) {
    crate::panel::deliver::deliver(
        app,
        crate::worker::Outcome::Developed {
            generation,
            turn: 0,
            kind: crate::finish::Source::SCENE,
            image: crate::worker::Developed::Halves(std::sync::Arc::new(crate::worker::Halves {
                width: 60,
                height: 40,
                pixels: Vec::new(),
            })),
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
            planes: None,
            white: crate::worker::WhiteBase::IDENTITY,
            seconds: 0.1,
            sharpen: None,
            sources: Vec::new(),
            learned: crate::worker::LearnedReport::Off,
            fills: crate::worker::FillReport::default(),
            settles,
        },
    );
}

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

/// Clarity dragged: the first move develops at once, the moves during
/// that develop ask nothing however long they go on or pause, and its
/// answer, the first round's with the settle still to come, sends the
/// newest of them alone. The settle's own answer, late, sends nothing.
#[test]
fn a_drag_develops_one_at_a_time_and_the_newest_move_next() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    let before = drag.generation();
    drag.to(10.0);
    let first = drag.generation();
    assert_eq!(first, before + 1, "the first move at once");
    drag.developing_the_panel();
    for by in [20.0, 30.0, 40.0] {
        drag.to(by);
        wait(DEBOUNCE_MS + 50);
        assert_eq!(drag.generation(), first, "one in flight: {by} waits");
    }
    answer(&drag.app, first, true);
    assert_eq!(drag.generation(), first + 1, "the newest, and one alone");
    drag.developing_the_panel();
    answer(&drag.app, first, false);
    assert_eq!(drag.generation(), first + 1, "the settle given way to");
    drag.developing_the_panel();

    // Nothing moved meanwhile: nothing is sent, and the next move is at
    // once again.
    answer(&drag.app, first + 1, true);
    assert_eq!(state.borrow().develop.live, None);
    assert_eq!(drag.generation(), first + 1);
    drag.to(50.0);
    assert_eq!(drag.generation(), first + 2);
    drag.developing_the_panel();
}

/// A section's switch thrown with nothing in flight develops at once,
/// on and off alike, and takes a slider's waiting rest with it. Thrown
/// again and again while that develop runs, it asks for one more, after
/// the rest: never one a click. And it is a step in the history as it
/// was, after the save's rest.
#[test]
fn a_section_s_switch_develops_at_once_and_a_run_of_them_once_more() {
    let (app, state, _worker, rest) = held_setup(1);
    let generation = || state.borrow().develop.generation;
    let landed = || {
        answer(&app, generation(), true);
        assert_eq!(state.borrow().develop.live, None);
    };
    let throw = |on: bool| {
        app.set_noise_enabled(on);
        app.invoke_develop_changed();
    };
    landed();
    let mut sent = generation();
    for on in [false, true] {
        throw(on);
        sent += 1;
        assert_eq!(generation(), sent, "at once: {on}");
        assert_eq!(state.borrow().develop.edit.noise.enabled, on);
        assert!(!state.borrow().develop.debounce.running());
        landed();
        wait(DEBOUNCE_MS + 50);
        assert_eq!(generation(), sent, "and nothing after it: {on}");
    }
    throw(false);
    sent += 1;
    assert_eq!(generation(), sent);
    for on in [true, false, true, false, true] {
        throw(on);
        wait(DEBOUNCE_MS / 3);
        assert_eq!(generation(), sent, "one in flight: {on} waits");
    }
    wait(DEBOUNCE_MS + 50);
    sent += 1;
    assert_eq!(generation(), sent, "one for the run");
    assert!(state.borrow().develop.edit.noise.enabled);
    landed();

    // A number typed waits for the rest, and rides in the switch's.
    app.set_denoise_strength(app.get_denoise_strength() * 0.5);
    app.invoke_develop_changed();
    assert_eq!(generation(), sent, "a number waits");
    assert!(state.borrow().develop.debounce.running());
    throw(false);
    sent += 1;
    assert_eq!(generation(), sent);
    assert!(!state.borrow().develop.debounce.running());
    landed();
    wait(DEBOUNCE_MS + 50);
    assert_eq!(generation(), sent, "sent once, with the switch");

    // Its step waits for the save's rest, though its develop did not.
    rest();
    let states = || state.borrow().sidecars[0].states();
    let before = states();
    for on in [false, true, false] {
        app.set_detail_enabled(on);
        app.invoke_develop_changed();
        landed();
    }
    assert_eq!(states(), before, "no step before the rest");
    rest();
    assert_eq!(states(), before + 1, "one step for the run");
}

/// What goes at once is a section switched and nothing else.
#[test]
fn only_a_switch_is_one() {
    let was = Edit::default();
    let with = |change: fn(&mut Edit)| {
        let mut now = was.clone();
        change(&mut now);
        only_a_switch(&was, &now)
    };
    assert!(!only_a_switch(&was, &was), "nothing changed");
    assert!(with(|e| e.noise.enabled = !e.noise.enabled));
    assert!(with(|e| e.sharpen.enabled = !e.sharpen.enabled));
    assert!(with(|e| e.detail.enabled = !e.detail.enabled));
    assert!(with(|e| e.lens.enabled = !e.lens.enabled));
    assert!(with(|e| e.lens_blur.enabled = !e.lens_blur.enabled));
    assert!(with(|e| e.film.enabled = !e.film.enabled));
    assert!(!with(|e| e.detail.clarity = 0.2));
    assert!(!with(|e| {
        e.noise.enabled = !e.noise.enabled;
        e.noise.strength = 0.2;
    }));
}

/// Let go over a develop of an older value: the last value is sent at
/// once. The older develop gives way and answers nothing, or its answer
/// was on its way already: either way the one waited on is the last
/// value's, and once that lands the next drag develops as it moves.
#[test]
fn a_release_sends_the_last_value_over_the_develop_in_flight() {
    for stale_lands in [false, true] {
        let (app, state, _worker, _) = held_setup(1);
        let drag = Held::press(app, &state, CLARITY);
        drag.to(10.0);
        let stale = drag.generation();
        drag.to(40.0);
        drag.release(40.0);
        let last = drag.generation();
        assert_eq!(last, stale + 1, "at the release, not its answer");
        drag.developing_the_panel();
        if stale_lands {
            answer(&drag.app, stale, true);
            drag.developing_the_panel();
        }
        answer(&drag.app, last, true);
        assert_eq!(state.borrow().develop.live, None, "answered");
        wait(DEBOUNCE_MS + 50);
        assert_eq!(drag.generation(), last, "and nothing after it");

        // Pressed off the handle, which jumps there: a move.
        let again = Held::press(drag.app, &state, CLARITY);
        assert_eq!(again.generation(), last + 1, "the next drag is live");
        again.developing_the_panel();
    }
}

/// Let go where the develop in flight already is: nothing more is sent.
#[test]
fn a_release_with_nothing_newer_sends_nothing() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    drag.to(10.0);
    let sent = drag.generation();
    drag.release(10.0);
    wait(DEBOUNCE_MS + 50);
    assert_eq!(drag.generation(), sent);
    drag.developing_the_panel();
}

/// A develop that failed is answered as one that landed is: the move
/// that waited on it goes next.
#[test]
fn a_failed_develop_lets_the_next_move_go() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    let fail = |generation| {
        crate::panel::deliver::deliver(
            &drag.app,
            crate::worker::Outcome::Failed {
                generation,
                message: "a test's".into(),
            },
        );
    };
    drag.to(10.0);
    let first = drag.generation();
    drag.to(20.0);
    fail(first);
    assert_eq!(drag.generation(), first + 1);
    drag.developing_the_panel();
    fail(first + 1);
    assert_eq!(state.borrow().develop.live, None);
    drag.to(30.0);
    assert_eq!(drag.generation(), first + 2);
}

/// The generation moved on by something else mid-drag (a frame opened
/// again, an undo, the Original): the develop in flight never answers,
/// and the next move is not held up by it.
#[test]
fn a_develop_overtaken_holds_no_move_up() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    drag.to(10.0);
    drag.to(20.0);
    state.borrow_mut().develop.generation += 1;
    let overtaken = drag.generation();
    drag.to(30.0);
    assert_eq!(drag.generation(), overtaken + 1);
    drag.developing_the_panel();
}

/// Clarity gone mid-drag with its tab, a move still waiting: no release
/// is heard, and the answer of the develop in flight sends it.
#[test]
fn a_slider_gone_mid_drag_has_its_last_value_developed() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    drag.to(10.0);
    let first = drag.generation();
    drag.to(40.0);
    drag.app.set_panel_tab("Crop".into());
    drag.app.invoke_tab_changed("Crop".into());
    assert!(!drag.app.global::<crate::SliderHold>().get_held());
    assert_eq!(drag.generation(), first);
    answer(&drag.app, first, true);
    assert_eq!(drag.generation(), first + 1);
    drag.developing_the_panel();
}

/// A drag of Clarity with a develop landed at each move and a pause past
/// the save's rest is one step of the history, where it was let go.
#[test]
fn a_drag_developed_as_it_moves_is_one_step() {
    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    let drag = Held::press(app, &state, CLARITY);
    let (before, pressed) = (states(), drag.generation());
    for by in [10.0, 20.0, 30.0] {
        drag.to(by);
        answer(&drag.app, drag.generation(), false);
        rest();
        assert_eq!(states(), before, "nothing kept while held");
    }
    assert_eq!(drag.generation(), pressed + 3, "a develop a move");
    drag.to(40.0);
    drag.release(40.0);
    assert_eq!(states(), before, "nor at the release itself");
    rest();
    assert_eq!(states(), before + 1, "the drag's one step");
    let kept = state.borrow().sidecars[0].current().detail.clarity;
    assert_eq!(kept, drag.app.get_detail_clarity());
}

/// Which frame of a drag shows its moves first, for the log's times
/// (`drag`): Clarity's the develop sent after the move, so not the one
/// in flight as it was made, nor that one's settle; one past the track's
/// end none; Temperature's the next.
#[test]
fn a_move_is_timed_to_the_frame_that_shows_it() {
    use crate::panel::drag::shows_by_test as shows;

    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    let before = drag.generation();
    // What a test before this one left waiting on the thread.
    shows(u64::MAX);
    drag.to(10.0);
    assert!(!shows(before), "the picture before the drag");
    drag.to(20.0);
    assert!(shows(before + 1), "the first move, on its develop");
    answer(&drag.app, before + 1, true);
    assert!(!shows(before + 1), "its settle shows no move");
    drag.to(2000.0);
    assert!(shows(before + 2), "the move made during the first");
    drag.release(2000.0);
    assert!(shows(before + 3), "the last, sent at the release");
    answer(&drag.app, before + 3, false);

    let end = Held::press(drag.app, &state, CLARITY);
    end.to(2000.0);
    answer(&end.app, end.generation(), false);
    answer(&end.app, end.generation(), false);
    assert!(shows(end.generation()));
    end.to(2010.0);
    assert!(!shows(u64::MAX), "past the track's end, nothing to show");
    end.release(2010.0);

    let (app, state, _worker, _) = held_setup(1);
    let white = Held::press(app, &state, "WhiteBalanceSection::temperature-slider");
    shows(u64::MAX);
    let on_screen = white.generation();
    white.to(10.0);
    assert!(shows(on_screen), "the viewport's own, on the next frame");
}

/// A drag of half a minute, each develop landed within a second of its
/// ask and the next sent at once, so the window is busy at every look:
/// the watch on a develop slow to land (`develop_wait`) says nothing.
/// The last one, which never lands, is said once, ten seconds on.
#[test]
fn a_long_drag_is_not_a_develop_slow_to_land() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    let t0 = std::time::Instant::now();
    let said = |s: u64| {
        let now = t0 + std::time::Duration::from_secs(s);
        crate::panel::develop_wait::tick(&state.borrow(), &drag.app, now)
    };
    drag.to(10.0);
    for s in 0..30 {
        let sent = drag.generation();
        drag.to(if s % 2 == 0 { 20.0 } else { 10.0 });
        answer(&drag.app, sent, true);
        assert_eq!(drag.generation(), sent + 1, "the next at once");
        assert!(drag.app.get_busy());
        assert!(!said(s), "{s} s into the drag, its develops landing");
    }
    // The last was sent, and first looked at, at 29 s.
    assert!(!said(38), "waited for 9 s");
    assert!(said(39), "waited for 10 s");
    assert!(!said(60), "once");
}

/// Clarity stepped once a second (a key, the wheel) with nothing
/// landing: each step asks a develop of its own, and the worker stuck
/// under them is still said, ten seconds after the first ask; a
/// landing then starts the wait again.
#[test]
fn steady_steps_with_nothing_landing_are_said() {
    let (app, state, _worker, _) = held_setup(1);
    let t0 = std::time::Instant::now();
    let said = |s: u64| {
        let now = t0 + std::time::Duration::from_secs(s);
        crate::panel::develop_wait::tick(&state.borrow(), &app, now)
    };
    let step = |s: u64| {
        let before = state.borrow().develop.generation;
        app.set_detail_clarity(0.01 * (s + 1) as f32);
        app.invoke_develop_changed();
        wait(DEBOUNCE_MS + 50);
        assert!(
            state.borrow().develop.generation > before,
            "{s} s: a develop asked"
        );
        assert!(app.get_busy());
    };
    for s in 0..10 {
        step(s);
        assert!(!said(s), "{s} s of asks");
    }
    step(10);
    assert!(said(10), "ten seconds after the first ask, nothing landed");
    assert!(!said(11), "once");
    // A landing, the next ask already on its way: a wait of its own.
    let asked = state.borrow().develop.generation;
    answer(&app, asked, false);
    step(12);
    assert!(!said(12));
    assert!(!said(21), "9 s after the landing");
    assert!(said(22), "10 s after it");
}

/// What still waits for the rest: Temperature, which the viewport draws
/// as it moves, held or not, and a step of Clarity's with no hold (a
/// key, the wheel, a typed number).
#[test]
fn a_white_balance_drag_and_a_step_wait_for_the_rest() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, "WhiteBalanceSection::temperature-slider");
    let before = drag.generation();
    drag.to(10.0);
    drag.to(20.0);
    assert_eq!(drag.generation(), before, "nothing as it moves");
    wait(DEBOUNCE_MS + 50);
    assert_eq!(drag.generation(), before + 1, "one at the rest");
    answer(&drag.app, before + 1, false);
    drag.release(20.0);

    drag.app.set_detail_clarity(0.3);
    drag.app.invoke_develop_changed();
    assert_eq!(drag.generation(), before + 1, "a step waits");
    wait(DEBOUNCE_MS + 50);
    assert_eq!(drag.generation(), before + 2);
}

/// The order a release comes in from the window: its own hearing of it
/// first (`side_buttons`), then the last move, which Slint kept back
/// until another event came, and the slider's release last. The last
/// move is the drag's: developed at the release, not after a rest.
#[test]
fn the_move_kept_back_to_the_release_is_developed_with_it() {
    use slint::winit_030::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    let drag = Held::press(app, &state, CLARITY);
    let before = states();
    drag.to(10.0);
    let first = drag.generation();
    drag.to(20.0);
    crate::panel::side_buttons::SideButtons::default().event(
        &drag.app,
        &WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Released,
            button: MouseButton::Left,
        },
    );
    drag.to(40.0);
    drag.release(40.0);
    assert_eq!(drag.generation(), first + 1, "one, of the last move");
    drag.developing_the_panel();
    wait(DEBOUNCE_MS + 50);
    assert_eq!(drag.generation(), first + 1, "and none after a rest");
    rest();
    assert_eq!(states(), before + 1, "the drag's one step");
}

/// A held move that changes nothing (the pointer past the track's end,
/// or let go where its last move was) develops nothing, then or later.
#[test]
fn a_held_move_that_changes_nothing_develops_nothing() {
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    drag.to(2000.0);
    assert_eq!(drag.app.get_detail_clarity(), 1.0, "past the end");
    let sent = drag.generation();
    answer(&drag.app, sent, false);
    drag.to(2010.0);
    drag.release(2010.0);
    wait(DEBOUNCE_MS + 50);
    assert_eq!(drag.generation(), sent);
}

/// A hold whose slider never hears its release ends at the window's next
/// event if that comes first, so a press straight after the release
/// takes a hold of its own that nothing left over ends.
#[test]
fn a_hold_let_go_ends_before_the_next_press() {
    use slint::winit_030::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    let (app, _state, _worker, _) = held_setup(1);
    let hold = app.global::<crate::SliderHold>();
    let mut hook = crate::panel::side_buttons::SideButtons::default();
    let mut left = |state| {
        hook.event(
            &app,
            &WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button: MouseButton::Left,
            },
        )
    };
    hold.set_held(true);
    left(ElementState::Released);
    assert!(hold.get_held(), "not ahead of Slint");
    left(ElementState::Pressed);
    assert!(!hold.get_held(), "before the press goes on");
    hold.set_held(true);
    wait(1);
    assert!(hold.get_held(), "the new one stands");
}

/// The Negative section reads and writes its edit: the film type,
/// the sampled base and its source, the exposure, the balance, the
/// points and the auto toggle, and the swatch shows the effective
/// base. Turning it on opens at zero exposure for every film type.
#[test]
fn negative_reads_and_shows_its_edit_and_opens_at_zero() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let mut edit = state.borrow().develop.edit.clone();
    edit.negative.enabled = true;
    edit.negative.film_type = greycard_edit::NegativeKind::BlackWhiteNegative;
    edit.negative.base = [0.7, 0.4, 0.25];
    edit.negative.base_source = greycard_edit::BaseSource::Sampled;
    edit.negative.exposure = 0.5;
    edit.negative.balance = [0.1, -0.2, 0.05];
    edit.negative.black = [0.05; 3];
    edit.negative.white = [1.9; 3];
    edit.negative.auto_black_white = false;
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_negative_enabled());
    assert_eq!(app.get_negative_film_type(), "black-white-negative");
    assert_eq!(app.get_negative_base_r(), 0.7);
    assert_eq!(app.get_negative_base_g(), 0.4);
    assert_eq!(app.get_negative_base_b(), 0.25);
    assert_eq!(app.get_negative_base_source(), "sampled");
    assert_eq!(
        app.get_negative_base_color(),
        negative_base_swatch(edit.negative.effective_base())
    );
    assert_eq!(app.get_negative_exposure(), 0.5);
    assert_eq!(app.get_negative_balance_r(), 0.1);
    assert_eq!(app.get_negative_balance_g(), -0.2);
    assert_eq!(app.get_negative_balance_b(), 0.05);
    assert_eq!(app.get_negative_black(), 0.05);
    assert_eq!(app.get_negative_white(), 1.9);
    assert!(!app.get_negative_auto_black_white());
    assert_eq!(read_edit(&app, &edit, None).negative, edit.negative);

    // The swatch's ends: black stays black, white stays white.
    assert_eq!(
        negative_base_swatch([0.0; 3]),
        slint::Color::from_rgb_u8(0, 0, 0)
    );
    assert_eq!(
        negative_base_swatch([1.0; 3]),
        slint::Color::from_rgb_u8(255, 255, 255)
    );

    // First turn-on opens at zero exposure, for every film type.
    for film_type in ["color-negative", "black-white-negative", "slide"] {
        let base = Edit::default();
        app.set_negative_enabled(true);
        app.set_negative_film_type(film_type.into());
        app.set_negative_exposure(0.0);
        let read = read_edit(&app, &base, None);
        assert!(read.negative.enabled);
        assert_eq!(read.negative.exposure, 0.0, "{film_type}");
    }
}

/// The negative's Points, one slider with Black and White its ends: a
/// screen reader meets each end as a slider of its own; an end moved
/// at or past the other, by a drag or a key, pushes it along and
/// keeps White 0.05 over Black; and the edit reads the points as the
/// two sliders wrote them.
#[test]
fn the_negatives_points_keep_their_gap() {
    use crate::testing::{press, press_shift, range_end, range_end_at, settle};
    use i_slint_backend_testing::{AccessibleRole, mock_elapsed_time};
    use slint::platform::Key;
    const POINTS: &str = "NegativeSection::points-slider";
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    for (_, _, set) in FOLDS {
        set(&app, true);
    }
    // NEGATIVE is the Film tab's.
    app.set_panel_tab("Film".into());
    app.set_collapsed_negative(false);
    app.set_negative_enabled(true);
    app.set_negative_film_type("color-negative".into());
    app.set_negative_auto_black_white(false);
    settle(&app);
    let ends = || (app.get_negative_black(), app.get_negative_white());
    let close =
        |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4;
    let read = || {
        let n = read_edit(&app, &Edit::default(), None).negative;
        (n.black[0], n.white[0])
    };
    let set = |black: f32, white: f32| {
        app.set_negative_black(black);
        app.set_negative_white(white);
        // A press now is never the second of a double-click.
        mock_elapsed_time(std::time::Duration::from_secs(2));
    };

    set(0.5, 2.0);
    for (end, label, value) in [("low", "Black", "0.5"), ("high", "White", "2")] {
        let e = range_end(&app, POINTS, end);
        assert_eq!(e.accessible_role(), Some(AccessibleRole::Slider), "{end}");
        assert_eq!(e.accessible_label().as_deref(), Some(label));
        assert_eq!(e.accessible_value().as_deref(), Some(value));
        assert_eq!(e.accessible_value_minimum(), Some(0.0));
        assert_eq!(e.accessible_value_maximum(), Some(4.0));
        assert_eq!(e.accessible_value_step(), Some(0.05));
        assert_eq!(e.accessible_enabled(), Some(true));
    }
    assert_eq!(read(), (0.5, 2.0));

    // Black dragged past White: White stays a gap over it.
    let (wx, _) = range_end_at(&app, POINTS, "high");
    let (x, y) = range_end_at(&app, POINTS, "low");
    crate::testing::drag(&app, &[(x, y), (x + 10.0, y), (wx + 30.0, y)]);
    let (black, white) = ends();
    assert!(black > 2.0, "{black}");
    assert!(close((black, white), (black, black + 0.05)), "{:?}", ends());
    assert!(close(read(), ends()), "{:?}", read());
    // White dragged past Black: Black stays a gap under it.
    set(1.5, 3.0);
    let (bx, _) = range_end_at(&app, POINTS, "low");
    let (x, y) = range_end_at(&app, POINTS, "high");
    crate::testing::drag(&app, &[(x, y), (x - 10.0, y), (bx - 30.0, y)]);
    let (black, white) = ends();
    assert!(white < 1.5, "{white}");
    assert!(close((black, white), (white - 0.05, white)), "{:?}", ends());
    assert!(close(read(), ends()), "{:?}", read());

    // The keys, Black's by a press on its handle, which moves nothing.
    set(0.5, 2.0);
    let (x, y) = range_end_at(&app, POINTS, "low");
    crate::testing::click(&app, x, y);
    assert_eq!(ends(), (0.5, 2.0));
    set(1.0, 1.05);
    press(&app, Key::UpArrow);
    assert!(close(ends(), (1.05, 1.1)), "{:?}", ends());
    press(&app, Key::DownArrow);
    assert!(close(ends(), (1.0, 1.1)), "{:?}", ends());
    press_shift(&app, Key::UpArrow);
    assert!(close(ends(), (1.25, 1.3)), "{:?}", ends());
    // White's, by period: a step down at the gap pushes Black down.
    press(&app, ".");
    press(&app, Key::DownArrow);
    assert!(close(ends(), (1.2, 1.25)), "{:?}", ends());
    press(&app, Key::UpArrow);
    assert!(close(ends(), (1.2, 1.3)), "{:?}", ends());
    assert!(close(read(), ends()), "{:?}", read());
}

/// What the window told the worker it shows of frame 0: at `zoom`, with
/// the view at fit or not.
fn showing(state: &Rc<Shared>, zoom: f32, fit: bool) {
    let mut st = state.borrow_mut();
    st.develop.zoom = if fit { 0.0 } else { zoom };
    st.develop.seen_told = Some(crate::worker::Seen {
        rect: [0.0, 0.0, 1.0, 1.0],
        zoom,
    });
}

/// The reduced develop of `generation` landed: a 60 by 40 picture's, by
/// two. False where there is no GPU to have a texture of.
fn answer_reduced(app: &App, generation: u64) -> bool {
    // Never let go of: a texture still waiting in a test's state goes
    // with its thread, and its device has to outlive it.
    static GPU: std::sync::OnceLock<Option<greycard_gpu::Context>> = std::sync::OnceLock::new();
    let texture = (GPU
        .get_or_init(|| greycard_gpu::Context::own().ok())
        .as_ref())
    .and_then(|g| g.viewport_texture(30, 20).ok());
    let Some(texture) = texture else {
        assert!(std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()));
        eprintln!("SKIPPED: a held slider's picture has no GPU to be on");
        return false;
    };
    crate::panel::deliver::deliver(
        app,
        crate::worker::Outcome::Developed {
            generation,
            turn: 0,
            kind: crate::finish::Source::SCENE,
            image: crate::worker::Developed::Reduced {
                texture,
                full: (60, 40),
            },
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
            planes: None,
            white: crate::worker::WhiteBase::IDENTITY,
            seconds: 0.1,
            sharpen: None,
            sources: Vec::new(),
            learned: crate::worker::LearnedReport::Off,
            fills: crate::worker::FillReport::default(),
            settles: true,
        },
    );
    true
}

/// The factor of the develop the window sent last and is still owed the
/// one in full of, if it was a reduced one.
fn reduced_by(state: &Rc<Shared>) -> Option<u32> {
    let st = state.borrow();
    let held = &st.develop.held_reduced;
    held.by.filter(|_| full_owed(&st))
}

/// Which held sliders are developed reduced: the picture's own Texture,
/// Clarity, Structure, and Dehaze, on a view at fit that shows it at half
/// its size or under. Every other slider, and those four zoomed in or on
/// a view too large for it, as they were.
#[test]
fn only_the_detail_sliders_at_fit_are_developed_reduced() {
    for (id, zoom, fit, by) in [
        (CLARITY, 0.378, true, Some(2)),
        ("DetailSection::texture-slider", 0.378, true, Some(2)),
        ("DetailSection::dehaze-slider", 0.196, true, Some(5)),
        ("DetailSection::structure-slider", 0.378, true, Some(2)),
        ("DetailSection::structure-slider", 1.0, false, None),
        ("SharpenSection::iterations-slider", 0.378, true, None),
        (CLARITY, 0.6, true, None),
        (CLARITY, 0.378, false, None),
        (CLARITY, 1.0, false, None),
    ] {
        let (app, state, _worker, _) = held_setup(1);
        let drag = Held::press(app, &state, id);
        drag.press_answered();
        showing(&state, zoom, fit);
        let before = drag.generation();
        drag.to(40.0);
        assert_eq!(drag.generation(), before + 1, "{id}: developed");
        assert_eq!(reduced_by(&state), by, "{id} at {zoom}, fit {fit}");
    }

    // A mask that reads the picture is drawn over the whole one, and a
    // view of no one frame (a compare's) says nothing it shows.
    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    drag.to(10.0);
    assert_eq!(reduced_by(&state), None, "nothing told of the view");
}

/// On a device not trusted with the reduced picture the four are
/// developed in full at fit too, as the slider moves, and the release
/// owes nothing.
#[test]
fn a_device_not_trusted_with_the_reduce_is_sent_none() {
    for id in [
        CLARITY,
        "DetailSection::texture-slider",
        "DetailSection::structure-slider",
        "DetailSection::dehaze-slider",
    ] {
        let (app, state, _worker, _) = held_setup(1);
        state.borrow_mut().develop.held_in_full = true;
        let drag = Held::press(app, &state, id);
        drag.press_answered();
        showing(&state, 0.196, true);
        let before = drag.generation();
        drag.to(40.0);
        assert_eq!(drag.generation(), before + 1, "{id}: developed");
        assert_eq!(reduced_by(&state), None, "{id}: in full");
        answer(&drag.app, drag.generation(), false);
        drag.release(40.0);
        assert_eq!(drag.generation(), before + 1, "{id}: nothing owed");
    }
}

/// Every develop along a held slider's drag is sent as one, reduced or
/// in full, so the worker makes it in short submissions the handle is
/// drawn between: the first, and the one the last's answer sends. The
/// release's is not, nor is a develop with no slider held.
#[test]
fn a_drag_s_develops_are_sent_as_a_held_slider_s() {
    for (id, by) in [
        ("SharpenSection::iterations-slider", None),
        (CLARITY, Some(2)),
    ] {
        let (app, state, worker, _) = held_setup(1);
        let slot = || worker.slot_by_test().map(|(kind, at, _)| (kind, at));
        // The open taken, or a develop would fold into it; from then on
        // what is sent stays in the slot.
        let began = std::time::Instant::now();
        while slot().is_some() {
            assert!(began.elapsed().as_secs() < 60, "the open is taken");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(worker.stop(), "what is sent stays in the slot");
        let drag = Held::press(app, &state, id);
        drag.press_answered();
        showing(&state, 0.378, true);
        drag.to(30.0);
        let first = drag.generation();
        assert_eq!(slot(), Some(("held", first)), "{id}");
        assert_eq!(reduced_by(&state), by, "{id}");
        drag.to(50.0);
        answer(&drag.app, first, false);
        assert_eq!(slot(), Some(("held", first + 1)), "{id}: the one waiting");
        drag.to(70.0);
        drag.release(70.0);
        assert_eq!(slot(), Some(("develop", first + 2)), "{id}: let go");
        answer(&drag.app, first + 2, false);
        drag.app.set_detail_clarity(0.9);
        drag.app.invoke_develop_changed();
        wait(DEBOUNCE_MS + 50);
        assert_eq!(slot(), Some(("develop", first + 3)), "{id}: none held");
    }
}

/// The release of a drag drawn reduced sends the develop in full: with
/// a move waiting, with none, with its last develop still in flight, and
/// after one that failed. And one landing after it was sent changes
/// nothing: the picture waited for is the one in full.
#[test]
fn a_release_after_a_reduced_develop_sends_the_one_in_full() {
    enum Case {
        MoveWaits,
        Landed,
        InFlight,
        Failed,
    }
    for case in [Case::MoveWaits, Case::Landed, Case::InFlight, Case::Failed] {
        let (app, state, _worker, _) = held_setup(1);
        let drag = Held::press(app, &state, CLARITY);
        showing(&state, 0.378, true);
        drag.to(10.0);
        let held = drag.generation();
        assert_eq!(reduced_by(&state), Some(2));
        let mut by = 10.0;
        match case {
            Case::MoveWaits => {
                drag.to(20.0);
                by = 20.0;
            }
            Case::Landed => {
                if !answer_reduced(&drag.app, held) {
                    return;
                }
                assert_eq!(drag.generation(), held, "held still: nothing more");
                assert!(crate::panel::viewport::settling(&state.borrow()));
                let st = state.borrow();
                assert_eq!(st.develop.shown_size, (60, 40), "the whole one's");
            }
            Case::InFlight => {}
            Case::Failed => crate::panel::deliver::deliver(
                &drag.app,
                crate::worker::Outcome::Failed {
                    generation: held,
                    message: "a test's".into(),
                },
            ),
        }
        drag.release(by);
        let full = drag.generation();
        assert_eq!(full, held + 1, "at the release");
        assert!(!full_owed(&state.borrow()), "in full");
        drag.developing_the_panel();
        // The reduced one, late.
        answer_reduced(&drag.app, held);
        assert_eq!(drag.generation(), full);
        assert!(
            !crate::panel::viewport::settling(&state.borrow()),
            "the late one is not the one on its way"
        );
        answer(&drag.app, full, false);
        wait(DEBOUNCE_MS + 50);
        assert_eq!(drag.generation(), full, "and nothing after it");
        let st = state.borrow();
        assert!(!crate::panel::viewport::settling(&st), "at rest");
        assert_eq!(
            st.develop.pending.as_ref().map(|l| l.generation),
            Some(full)
        );
    }
}

/// A drag that sent no reduced develop is let go of as it was: with
/// nothing newer than its last develop, landed or in flight, the release
/// sends nothing. So is one whose reduced develop the worker made in
/// full, as the picture landed says.
#[test]
fn a_release_with_nothing_owed_sends_nothing() {
    for (id, zoom, fit) in [
        (CLARITY, 1.0, false),
        (CLARITY, 0.6, true),
        ("SharpenSection::iterations-slider", 0.378, true),
        (CLARITY, 0.378, true),
    ] {
        for lands in [true, false] {
            let (app, state, _worker, _) = held_setup(1);
            let drag = Held::press(app, &state, id);
            drag.press_answered();
            showing(&state, zoom, fit);
            drag.to(40.0);
            let sent = drag.generation();
            let reduced = reduced_by(&state).is_some();
            if reduced && !lands {
                continue;
            }
            if lands {
                answer(&drag.app, sent, true);
                assert!(!full_owed(&state.borrow()), "{id}: it was in full");
            }
            drag.release(40.0);
            wait(DEBOUNCE_MS + 50);
            assert_eq!(drag.generation(), sent, "{id} at {zoom}, lands {lands}");
        }
    }
}

/// Moves along a drag drawn reduced keep the rule of one in flight and
/// the newest next, each reduced; the frame of each counts as the first
/// to show its move, and the watch on a slow develop hears of none.
#[test]
fn a_drag_s_reduced_develops_go_one_at_a_time() {
    use crate::panel::drag::shows_by_test as shows;

    let (app, state, _worker, rest) = held_setup(1);
    let states = || state.borrow().sidecars[0].states();
    let drag = Held::press(app, &state, CLARITY);
    let before = states();
    showing(&state, 0.378, true);
    shows(u64::MAX);
    drag.to(10.0);
    let first = drag.generation();
    drag.to(20.0);
    drag.to(30.0);
    assert_eq!(drag.generation(), first, "one in flight");
    if !answer_reduced(&drag.app, first) {
        return;
    }
    assert!(shows(first), "the first move's frame");
    assert_eq!(drag.generation(), first + 1, "the newest next");
    assert_eq!(reduced_by(&state), Some(2));
    drag.developing_the_panel();
    assert!(answer_reduced(&drag.app, first + 1));
    assert!(!drag.app.get_busy(), "no develop waited for");
    assert!(shows(first + 1), "the waiting move's");
    rest();
    assert_eq!(states(), before, "nothing kept while held");
    drag.release(30.0);
    assert_eq!(drag.generation(), first + 2);
    rest();
    assert_eq!(states(), before + 1, "the drag's one step");
}

/// A slider gone mid-drag with its tab has no release: the develop in
/// full is sent as the tab changes, whether the reduced one landed or
/// not. And a view zoomed in while the slider is held has it at once.
#[test]
fn a_reduced_picture_is_never_left_up() {
    for lands in [true, false] {
        let (app, state, _worker, _) = held_setup(1);
        let drag = Held::press(app, &state, CLARITY);
        showing(&state, 0.378, true);
        drag.to(10.0);
        let held = drag.generation();
        if lands && !answer_reduced(&drag.app, held) {
            return;
        }
        drag.app.set_panel_tab("Crop".into());
        drag.app.invoke_tab_changed("Crop".into());
        assert_eq!(drag.generation(), held + 1, "lands {lands}");
        assert!(!full_owed(&state.borrow()));
        drag.developing_the_panel();
    }

    // The hold gone some way nothing tells the window of: its answer.
    let (app, state, worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    showing(&state, 0.378, true);
    drag.to(10.0);
    let held = drag.generation();
    hold_dropped(&drag.app);
    assert!(answer_reduced(&drag.app, held));
    assert_eq!(drag.generation(), held + 1);
    assert!(!full_owed(&state.borrow()));

    let drag = Held::press(drag.app, &state, CLARITY);
    drag.to(40.0);
    let held = drag.generation();
    assert!(answer_reduced(&drag.app, held) && full_owed(&state.borrow()));
    full_when_due(&mut state.borrow_mut(), &drag.app, &worker);
    assert_eq!(drag.generation(), held, "held at fit: as it is");
    showing(&state, 1.0, false);
    full_when_due(&mut state.borrow_mut(), &drag.app, &worker);
    assert_eq!(drag.generation(), held + 1, "zoomed in: in full");
    assert!(!full_owed(&state.borrow()));
    full_when_due(&mut state.borrow_mut(), &drag.app, &worker);
    assert_eq!(drag.generation(), held + 1, "once");
}

/// The reduced picture on the window's own renderer: up at half the
/// size, drawn over the frame of the whole one, so the view's geometry
/// is what it was; and the one in full after it whole again.
#[test]
fn a_reduced_picture_is_drawn_over_the_whole_one_s_frame() {
    let Ok(gpu) = greycard_gpu::Context::own() else {
        assert!(std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()));
        eprintln!("SKIPPED: a held slider's picture has no GPU to be drawn on");
        return;
    };
    let (app, state, _worker, _) = held_setup(1);
    // The device goes with the test, even a failing one, not with the
    // thread's last timer.
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
                st.develop.pending = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    let mut st = state.borrow_mut();
    st.develop.renderer = Some(crate::render::Renderer::new(gpu.device(), gpu.queue()));
    let mut land = |image: crate::worker::Developed| {
        st.develop.pending = Some(crate::panel::deliver::Landed {
            image,
            kind: crate::finish::Source::SCENE,
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
            planes: None,
            white: crate::worker::WhiteBase::IDENTITY,
            generation: st.develop.generation,
            full: None,
        });
        crate::panel::startup::land_pending(&mut st, &app);
        let renderer = st.develop.renderer.as_ref().unwrap();
        (
            st.develop.source_size,
            renderer.developed_size(),
            renderer.reduced_by(),
        )
    };
    let full = (61, 41);
    let texture = |w, h| gpu.viewport_texture(w, h).unwrap();
    let whole = land(crate::worker::Developed::Texture(texture(61, 41)));
    assert_eq!(whole, (full, Some(full), 1));
    let reduced = land(crate::worker::Developed::Reduced {
        texture: texture(31, 21),
        full,
    });
    assert_eq!(reduced, (full, Some(full), 2));
    let whole = land(crate::worker::Developed::Texture(texture(61, 41)));
    assert_eq!(whole, (full, Some(full), 1));
}

/// [`held_setup`]'s window with a film on and its develop asked for.
fn film_setup() -> (App, Rc<Shared>, Rc<crate::worker::Worker>, impl Fn()) {
    let (app, state, worker, rest) = held_setup(1);
    let pack = greycard_engine::film::use_made_pack();
    let negative = greycard_engine::film::default_negative(&pack).unwrap();
    let paper = greycard_engine::film::default_paper(&pack, &negative).unwrap();
    app.set_film_negative(negative.into());
    app.set_film_paper(paper.into());
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    rest();
    assert!(state.borrow().develop.edit.film.acts());
    (app, state, worker, rest)
}

const EXPOSURE: &str = "LightSection::exposure";

/// Under a film the Exposure, which it spends, and a Bloom are drawn
/// reduced while held at fit, and in full at 1:1 and on a view too large
/// for it; the Highlights, which the finish draws over the print, ask for
/// no develop.
#[test]
fn under_a_film_a_held_exposure_is_developed_reduced_at_fit() {
    for (zoom, fit, by) in [
        (0.378, true, Some(2)),
        (0.256, true, Some(3)),
        (0.6, true, None),
        (0.378, false, None),
        (1.0, false, None),
    ] {
        let (app, state, _worker, _) = film_setup();
        let drag = Held::press(app, &state, EXPOSURE);
        drag.press_answered();
        showing(&state, zoom, fit);
        let before = drag.generation();
        drag.to(40.0);
        assert_eq!(drag.generation(), before + 1, "developed at {zoom}");
        assert_eq!(reduced_by(&state), by, "at {zoom}, fit {fit}");
        if by.is_some() {
            drag.release(40.0);
            assert_eq!(drag.generation(), before + 1, "its print lands first");
            if !answer_reduced(&drag.app, before + 1) {
                return;
            }
            assert_eq!(drag.generation(), before + 2, "the whole print");
            assert!(!full_owed(&state.borrow()));
            let st = state.borrow();
            assert_eq!(st.develop.edit.light.exposure, drag.app.get_exposure());
        }
    }
    let (app, state, _worker, _) = film_setup();
    let drag = Held::press(app, &state, "LightSection::highlights-slider");
    showing(&state, 0.378, true);
    let before = drag.generation();
    drag.to(40.0);
    assert_eq!(drag.generation(), before, "the finish's");
}

/// Held still under a film, the whole print is made without a release:
/// once, a rest after the last move, the reduced one landed or in
/// flight. The next move is drawn reduced again at once, the whole print
/// giving way to it, and the release owes what it always did. A Detail
/// slider with no film held still is left reduced, as it was.
#[test]
fn a_pause_under_a_film_makes_the_whole_print() {
    for landed in [true, false] {
        let (app, state, _worker, _) = film_setup();
        let drag = Held::press(app, &state, EXPOSURE);
        drag.press_answered();
        showing(&state, 0.378, true);
        drag.to(10.0);
        let held = drag.generation();
        wait(DEBOUNCE_MS / 2);
        assert_eq!(reduced_by(&state), Some(2));
        if landed && !answer_reduced(&drag.app, held) {
            return;
        }
        drag.to(20.0);
        let mut sent = drag.generation();
        if landed {
            assert_eq!(sent, held + 1);
            assert!(answer_reduced(&drag.app, sent));
        }
        wait(DEBOUNCE_MS / 2 + 50);
        assert_eq!(drag.generation(), sent, "the rest starts over at a move");
        wait(DEBOUNCE_MS);
        if !landed {
            assert_eq!(drag.generation(), sent, "one in flight");
            assert!(answer_reduced(&drag.app, sent));
            // The move that waited, reduced, before the whole print.
            sent += 1;
            assert_eq!(drag.generation(), sent);
            assert!(answer_reduced(&drag.app, sent));
        }
        sent += 1;
        assert_eq!(drag.generation(), sent, "landed {landed}: the whole print");
        assert!(!full_owed(&state.borrow()));
        wait(3 * DEBOUNCE_MS);
        assert_eq!(drag.generation(), sent, "once");

        // It has not landed: the next move does not wait for it.
        drag.to(30.0);
        assert_eq!(drag.generation(), sent + 1, "at once");
        assert_eq!(reduced_by(&state), Some(2));
        drag.to(40.0);
        assert_eq!(drag.generation(), sent + 1, "reduced ones one at a time");
        assert!(answer_reduced(&drag.app, sent + 1));
        assert_eq!(drag.generation(), sent + 2);
        assert_eq!(reduced_by(&state), Some(2), "moving again");
        wait(DEBOUNCE_MS / 2);
        drag.release(40.0);
        assert!(answer_reduced(&drag.app, sent + 2));
        assert_eq!(drag.generation(), sent + 3);
        assert!(!full_owed(&state.borrow()));
        answer(&drag.app, sent + 3, false);
        wait(3 * DEBOUNCE_MS);
        assert_eq!(drag.generation(), sent + 3, "and nothing after the release");
    }

    // Let go after the whole print of a pause: nothing is owed.
    let (app, state, _worker, _) = film_setup();
    let drag = Held::press(app, &state, EXPOSURE);
    drag.press_answered();
    showing(&state, 0.378, true);
    drag.to(10.0);
    assert!(answer_reduced(&drag.app, drag.generation()));
    wait(DEBOUNCE_MS + 50);
    let whole = drag.generation();
    answer(&drag.app, whole, true);
    drag.release(10.0);
    assert_eq!(drag.generation(), whole);

    let (app, state, _worker, _) = held_setup(1);
    let drag = Held::press(app, &state, CLARITY);
    showing(&state, 0.378, true);
    drag.to(10.0);
    let held = drag.generation();
    assert!(answer_reduced(&drag.app, held));
    wait(3 * DEBOUNCE_MS);
    assert_eq!(drag.generation(), held, "no film: as it was");
}

/// Under a film the whole print is asked for only once the reduced one
/// of the drag's last move has landed, which stays up while it is made:
/// at a release, with a move waiting or none, and at a pause with one
/// waiting. A view zoomed in has it at once, and so has a drag whose last
/// reduced develop failed.
#[test]
fn a_film_s_last_reduced_print_lands_before_the_whole_one() {
    for (waits, pauses) in [(false, false), (true, false), (true, true)] {
        let (app, state, worker, _) = film_setup();
        let drag = Held::press(app, &state, EXPOSURE);
        drag.press_answered();
        showing(&state, 0.378, true);
        drag.to(10.0);
        let mut last = drag.generation();
        if waits {
            drag.to(20.0);
            assert_eq!(drag.generation(), last, "one in flight");
        }
        if pauses {
            wait(DEBOUNCE_MS + 50);
            assert_eq!(drag.generation(), last, "still in flight");
            if !answer_reduced(&drag.app, last) {
                return;
            }
            last += 1;
        } else {
            drag.release(if waits { 20.0 } else { 10.0 });
            last += u64::from(waits);
        }
        let what = format!("waits {waits}, pauses {pauses}");
        assert_eq!(drag.generation(), last, "{what}");
        assert!(full_owed(&state.borrow()), "{what}: the last move's");
        {
            let st = state.borrow();
            assert_eq!(st.develop.edit.light.exposure, drag.app.get_exposure());
        }
        // A frame drawn meanwhile asks for nothing more.
        full_when_due(&mut state.borrow_mut(), &drag.app, &worker);
        assert_eq!(drag.generation(), last, "{what}");
        if !answer_reduced(&drag.app, last) {
            return;
        }
        assert_eq!(drag.generation(), last + 1, "{what}: the whole one");
        assert!(!full_owed(&state.borrow()));
        answer(&drag.app, last + 1, false);
        wait(3 * DEBOUNCE_MS);
        assert_eq!(drag.generation(), last + 1, "{what}: and nothing after");
    }

    for zoomed in [true, false] {
        let (app, state, worker, _) = film_setup();
        let drag = Held::press(app, &state, EXPOSURE);
        drag.press_answered();
        showing(&state, 0.378, true);
        drag.to(10.0);
        let last = drag.generation();
        drag.release(10.0);
        assert_eq!(drag.generation(), last);
        if zoomed {
            showing(&state, 1.0, false);
            full_when_due(&mut state.borrow_mut(), &drag.app, &worker);
        } else {
            crate::panel::deliver::deliver(
                &drag.app,
                crate::worker::Outcome::Failed {
                    generation: last,
                    message: "a test's".into(),
                },
            );
        }
        assert_eq!(drag.generation(), last + 1, "zoomed {zoomed}");
        assert!(!full_owed(&state.borrow()));
    }
}

/// The window's check of a film's sliders by itself: what the print is
/// made by is developed reduced, one or several; with no film on, or
/// with anything else moved beside them, in full.
#[test]
fn what_a_film_prints_by_is_developed_reduced() {
    let (_app, state, _worker, _) = film_setup();
    showing(&state, 0.378, true);
    let was = {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments.push(Default::default());
        st.develop.edit.clone()
    };
    let by = |on: bool, moved: fn(&mut Edit)| {
        let mut st = state.borrow_mut();
        let mut was = was.clone();
        was.film.enabled = on;
        st.develop.edit = was.clone();
        moved(&mut st.develop.edit);
        assert_ne!(was, st.develop.edit, "moved");
        held_by(&mut st, &was)
    };
    let print: [fn(&mut Edit); 7] = [
        |e| e.light.exposure += 0.2,
        |e| {
            e.effects.bloom.enabled = true;
            e.effects.bloom.amount = 0.3;
        },
        |e| e.film.exposure += 0.2,
        |e| e.film.grain_amount += 0.2,
        |e| e.film.grain_color_amount = Some(0.2),
        |e| e.film.halation_amount += 0.2,
        |e| e.film.format = greycard_edit::FilmFormat::FourFive,
    ];
    for (i, moved) in print.into_iter().enumerate() {
        assert_eq!(by(true, moved), Some(2), "{i}");
        assert_eq!(by(false, moved), None, "{i} with no film");
    }
    assert_eq!(by(true, |e| e.detail.clarity = 0.2), Some(2), "a Detail's");
    assert_eq!(by(true, |e| e.film.enabled = false), None, "switched off");
    assert_eq!(by(true, |e| e.sharpen.radius += 0.1), None, "Sharpen");
    assert_eq!(by(true, |e| e.light.tone.contrast += 0.1), None);
    let beside = by(true, |e| {
        e.light.exposure += 0.2;
        e.noise.strength += 0.1;
    });
    assert_eq!(beside, None, "with another beside it");

    // A mask that reads the picture, there before the move, reads the
    // whole one, with every Detail slider at zero too; a drawn one reads
    // none.
    use greycard_edit::mask::{Component, Shape};
    let under = |shape: Shape, moved: fn(&mut Edit)| {
        let mut was = was.clone();
        was.adjustments[0].mask.components.push(Component {
            shape,
            ..Default::default()
        });
        assert!(was.detail.options().is_none() && was.detail.dehaze_options().is_none());
        let mut st = state.borrow_mut();
        st.develop.edit = was.clone();
        moved(&mut st.develop.edit);
        held_by(&mut st, &was)
    };
    let drawn = Shape::Linear {
        from: [0.5, 0.1],
        to: [0.5, 0.4],
        curvature: 0.0,
    };
    for (i, moved) in print.into_iter().enumerate() {
        assert_eq!(under(Shape::color_at(20.0), moved), None, "{i}, color");
        assert_eq!(under(drawn.clone(), moved), Some(2), "{i}, drawn");
    }
}

/// The window's check by itself: an edit with nothing moved but the
/// picture's own Detail sliders is developed reduced, one or several;
/// one with anything else moved, beside them or alone, is not.
#[test]
fn a_held_move_of_anything_else_is_developed_in_full() {
    let (_app, state, _worker, _) = held_setup(1);
    showing(&state, 0.378, true);
    let was = {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments.push(Default::default());
        st.develop.edit.clone()
    };
    let by = |moved: fn(&mut Edit)| {
        let mut st = state.borrow_mut();
        st.develop.edit = was.clone();
        moved(&mut st.develop.edit);
        assert_ne!(was, st.develop.edit, "moved");
        held_by(&mut st, &was)
    };
    assert_eq!(by(|e| e.detail.texture = 0.2), Some(2));
    assert_eq!(by(|e| e.detail.clarity = 0.2), Some(2));
    assert_eq!(by(|e| e.detail.structure = 0.2), Some(2));
    assert_eq!(by(|e| e.detail.dehaze = 0.2), Some(2));
    assert_eq!(by(|e| e.sharpen.radius += 0.1), None, "Sharpen");
    assert_eq!(by(|e| e.sharpen.iterations += 1), None, "Sharpen");
    assert_eq!(by(|e| e.noise.strength += 0.1), None, "Noise");
    assert_eq!(
        by(|e| e.adjustments[0].look.detail.structure = 0.2),
        None,
        "a mask's"
    );
    assert_eq!(by(|e| e.adjustments[0].look.detail.clarity = 0.2), None);
    assert_eq!(
        by(|e| {
            e.detail.structure = 0.2;
            e.sharpen.radius += 0.1;
        }),
        None,
        "with another beside it"
    );
}

/// Over a film's print a mask's light is the film's: moved, whatever
/// moved it, the film is printed again, one print at a time and the
/// newest next; not for a slider the finish has, nor again once it has
/// been sent, nor with no film on show.
#[test]
fn a_masks_light_under_a_film_prints_it_again() {
    let (app, state, worker, _) = held_setup(1);
    let mut panel = state.borrow().develop.edit.clone();
    panel.film.enabled = true;
    panel.film.negative = "n".into();
    panel.film.paper = "p".into();
    let mut look = greycard_edit::Look::default();
    look.light.exposure = -1.0;
    panel.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        mask: greycard_edit::Mask {
            components: vec![greycard_edit::mask::Component::default()],
            ..Default::default()
        },
        look,
        ..Default::default()
    });
    let generation = || state.borrow().develop.generation;
    let due = |panel: &Edit| film_light_when_due(&mut state.borrow_mut(), &app, &worker, panel);
    let film = crate::finish::Source::Film(Default::default());
    state.borrow_mut().develop.live = None;

    let before = generation();
    due(&panel);
    assert_eq!(generation(), before, "no print on show");
    state.borrow_mut().develop.drawn_kind = film;
    due(&panel);
    assert_eq!(generation(), before + 1);
    assert_eq!(state.borrow().develop.edit.adjustments, panel.adjustments);
    due(&panel);
    panel.adjustments[0].look.light.tone.shadows = 1.0;
    due(&panel);
    assert_eq!(generation(), before + 1, "sent once, and not for Shadows");

    // Moved twice with that one in flight: the newest follows it, in
    // full, whatever another slider's drag before was reduced by.
    state.borrow_mut().develop.held_reduced.by = Some(2);
    for opacity in [0.8, 0.6] {
        panel.adjustments[0].opacity = opacity;
        due(&panel);
    }
    assert_eq!(generation(), before + 1, "one in flight");
    state.borrow_mut().develop.live = Some((before + 1, true));
    develop_answered(&mut state.borrow_mut(), &app);
    assert_eq!(generation(), before + 2);
    assert_eq!(state.borrow().develop.edit.adjustments[0].opacity, 0.6);
    assert!(!full_owed(&state.borrow()), "sent in full");
    due(&panel);
    assert_eq!(generation(), before + 2);

    // A mask the print went without, answered: once more, once.
    {
        let mut st = state.borrow_mut();
        st.develop.live = None;
        st.develop.film_mask_landed = true;
    }
    due(&panel);
    due(&panel);
    assert_eq!(generation(), before + 3);

    // The Original on show is not asked of.
    panel.adjustments[0].opacity = 0.4;
    state.borrow_mut().develop.peek = Some(panel.clone());
    state.borrow_mut().develop.live = None;
    due(&panel);
    assert_eq!(generation(), before + 3);
}

/// A mask's light moved by a held slider under a film is sent as any
/// held slider's develop, the first and the one that waited, though an
/// earlier drag was left at its pause; let go, or moved by anything
/// else, as a develop.
#[test]
fn a_masks_light_dragged_under_a_film_is_sent_as_a_held_slider_s() {
    let (app, state, worker, _) = held_setup(1);
    let slot = || worker.slot_by_test().map(|(kind, at, _)| (kind, at));
    // The open taken, or a develop would fold into it; from then on what
    // is sent stays in the slot.
    let began = std::time::Instant::now();
    while slot().is_some() {
        assert!(began.elapsed().as_secs() < 60, "the open is taken");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(worker.stop(), "what is sent stays in the slot");
    let mut panel = state.borrow().develop.edit.clone();
    panel.film.enabled = true;
    panel.film.negative = "n".into();
    panel.film.paper = "p".into();
    panel.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        mask: greycard_edit::Mask {
            components: vec![greycard_edit::mask::Component::default()],
            ..Default::default()
        },
        ..Default::default()
    });
    {
        let mut st = state.borrow_mut();
        st.develop.drawn_kind = crate::finish::Source::Film(Default::default());
        st.develop.live = None;
        st.develop.held_reduced.paused = true;
    }
    let before = state.borrow().develop.generation;
    let mut to = |exposure: f32| {
        panel.adjustments[0].look.light.exposure = exposure;
        film_light_when_due(&mut state.borrow_mut(), &app, &worker, &panel);
    };
    let hold = app.global::<crate::SliderHold>();
    hold.set_held(true);
    to(-0.5);
    assert_eq!(slot(), Some(("held", before + 1)));
    to(-1.0);
    develop_answered(&mut state.borrow_mut(), &app);
    assert_eq!(slot(), Some(("held", before + 2)), "the one waiting");
    to(-1.5);
    hold.set_held(false);
    slider_released(&mut state.borrow_mut(), &app, &worker);
    assert_eq!(slot(), Some(("develop", before + 3)), "let go");
    develop_answered(&mut state.borrow_mut(), &app);
    to(-2.0);
    assert_eq!(slot(), Some(("develop", before + 4)), "none held");
}
