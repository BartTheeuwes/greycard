use i_slint_backend_testing::ElementHandle;
use slint::platform::PointerEventButton;

use super::*;
use crate::testing::{folder, state_for, window};
use crate::{Thumb, cells};

/// The window put in `tiling`.
fn lay(app: &App, tiling: Tiling) {
    app.global::<StripLook>().set_tiling(shown(tiling));
}

/// A window 1500 wide over `count` frames, its strip laid out.
fn strip(count: usize) -> App {
    let app = window(count);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    app
}

/// The window's `changed` handlers run, and the layout they ask for.
fn settle() {
    for _ in 0..10 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
        slint::platform::update_timers_and_animations();
    }
}

/// How many of `id` are drawn with a size.
fn drawn(app: &App, id: &str) -> usize {
    ElementHandle::find_by_element_id(app, id)
        .filter(|e| e.size().width > 0.0 && e.size().height > 0.0)
        .count()
}

/// The row is laid out in the look the window has: tiles with the
/// lines chosen, or fitted, which has neither whatever is chosen.
#[test]
fn the_row_is_laid_out_in_the_windows_look() {
    let app = strip(4);
    assert_eq!(look(&app), strip::Look::default());
    let kept = settings::StripLook {
        layout: Tiling::Even,
        names: false,
        ratings: RatingsAndFlagsDisplay::Below,
        marks: false,
        dividers: false,
    };
    show(&app, kept);
    assert_eq!(
        look(&app),
        strip::Look::new(Tiling::Even, false, true).with_dividers(false)
    );
    assert_eq!(chosen(&app), kept);
    let kept = settings::StripLook {
        layout: Tiling::Fitted,
        ..kept
    };
    show(&app, kept);
    assert_eq!(look(&app), strip::Look::fitted().with_dividers(false));
    // The lines chosen are kept for the tiles' return.
    assert_eq!(chosen(&app), kept);
}

/// The strip is as tall as its look needs: each line put away gives
/// its 18 px to the viewport, a cell with no line takes 3 for a
/// label's band, and a fitted picture has no ring's room round it and
/// starts right under the bar.
#[test]
fn the_strip_is_as_tall_as_its_look_needs() {
    let app = strip(4);
    let (_state, _worker) = state_for(&app, folder(4));
    let look = app.global::<StripLook>();
    let all = app.get_strip_h();
    let foot = all - 4.0 - 18.0 - (strip::PHOTO + 2.0 * strip::RING) - 18.0;
    assert!(foot >= 12.0, "{foot}");
    assert_eq!(app.get_strip_photo_top(), 4.0 + 18.0 + strip::RING);
    look.set_ratings(UiRatingsAndFlagsDisplay::Photo);
    assert_eq!(app.get_strip_h(), all - 18.0);
    look.set_ratings(UiRatingsAndFlagsDisplay::Hidden);
    assert_eq!(app.get_strip_h(), all - 18.0);
    look.set_names(false);
    assert_eq!(app.get_strip_h(), all - 36.0 + 3.0);
    assert_eq!(app.get_strip_photo_top(), 4.0 + strip::RING);
    lay(&app, Tiling::Fitted);
    assert_eq!(app.get_strip_h(), strip::PHOTO + 3.0 + foot);
    assert_eq!(app.get_strip_photo_top(), 0.0);
    // The lines chosen add nothing to a fitted strip.
    look.set_names(true);
    look.set_ratings(UiRatingsAndFlagsDisplay::Below);
    assert_eq!(app.get_strip_h(), strip::PHOTO + 3.0 + foot);
    lay(&app, Tiling::Shaped);
    assert_eq!(app.get_strip_h(), all);
}

/// A cell draws the lines its look has and no others, and the cells
/// are where the layout of that look puts them, a divider apart:
/// tiles from the pad, fitted pictures from the row's start.
#[test]
fn a_cell_draws_the_lines_its_look_has() {
    let app = strip(6);
    let (_state, _worker) = state_for(&app, folder(6));
    let look = app.global::<StripLook>();
    settle();
    let cells_drawn = drawn(&app, "Filmstrip::cell");
    assert_eq!(cells_drawn, 6);
    assert_eq!(drawn(&app, "Filmstrip::name-text"), 6);
    assert_eq!(drawn(&app, "Filmstrip::cell-stack"), 0, "no stack");
    let lefts = |app: &App| {
        let mut xs: Vec<(f32, f32)> = ElementHandle::find_by_element_id(app, "Filmstrip::cell")
            .map(|e| (e.absolute_position().x, e.size().width))
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        xs
    };
    let placed = |app: &App| {
        let layout = cells::strip_layout(app);
        (0..6)
            .map(|row| {
                let (left, width) = layout.place(row).unwrap();
                (app.get_edge_l() + left, width)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(lefts(&app), placed(&app));
    assert_eq!(lefts(&app)[1].0 - lefts(&app)[0].0, 141.0 + strip::DIVIDER);
    look.set_names(false);
    settle();
    assert_eq!(drawn(&app, "Filmstrip::name-text"), 0);
    assert_eq!(drawn(&app, "Filmstrip::cell"), 6);
    look.set_names(true);
    lay(&app, Tiling::Fitted);
    settle();
    assert_eq!(drawn(&app, "Filmstrip::name-text"), 0);
    assert_eq!(
        ElementHandle::find_by_element_id(&app, "Filmstrip::cell-stars").count(),
        0
    );
    assert_eq!(lefts(&app), placed(&app));
    assert_eq!(lefts(&app)[0], (app.get_edge_l(), 137.0));
    assert_eq!(lefts(&app)[1].0 - lefts(&app)[0].0, 137.0 + strip::DIVIDER);
    look.set_dividers(false);
    settle();
    assert_eq!(lefts(&app), placed(&app));
    assert_eq!(lefts(&app)[1].0 - lefts(&app)[0].0, 137.0);
}

/// On the frame, or edge to edge, a rating and a flag are read on the
/// picture, the stars as a count, and a frame with neither shows
/// nothing there. Hidden hides them in every layout.
#[test]
fn a_rating_is_read_where_its_place_puts_it() {
    let app = strip(3);
    cells::set_rows(
        &app,
        (0..3)
            .map(|i| Thumb {
                name: "IMG_0000.CR3".into(),
                image: slint::Image::default(),
                rating: if i == 1 { 4 } else { 0 },
                flag: if i == 1 { 1 } else { 0 },
                ..Default::default()
            })
            .collect(),
    );
    let (_state, _worker) = state_for(&app, folder(3));
    let look = app.global::<StripLook>();
    settle();
    let marks = |app: &App| {
        ElementHandle::find_by_element_id(app, "Filmstrip::over-marks")
            .filter(|e| e.size().width > 0.0)
            .map(|e| {
                (
                    e.absolute_position().x,
                    e.size().width,
                    e.accessible_label().unwrap_or_default().to_string(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert!(marks(&app).is_empty(), "the bottom line holds them");
    // Hidden, a tile shows them nowhere.
    look.set_ratings(UiRatingsAndFlagsDisplay::Hidden);
    settle();
    assert!(marks(&app).is_empty(), "{:?}", marks(&app));
    // On a tile's photo, and below the photo read on it edge to edge.
    for (tiling, ratings) in [
        (Tiling::Shaped, UiRatingsAndFlagsDisplay::Photo),
        (Tiling::Fitted, UiRatingsAndFlagsDisplay::Below),
    ] {
        lay(&app, tiling);
        look.set_ratings(ratings);
        settle();
        let said = marks(&app);
        assert_eq!(said.len(), 1, "{said:?}");
        let (x, width, label) = &said[0];
        assert_eq!(label, "4 stars, pick");
        // On the second frame's picture, and narrow enough for the
        // narrowest the strip draws.
        let layout = cells::strip_layout(&app);
        let (left, _) = layout.place(1).unwrap();
        let (inset, photo, _) = layout.photo(1).unwrap();
        let ring = look.get_ring();
        let picture = app.get_edge_l() + left + inset + ring;
        assert!(*x >= picture && x + width <= picture + photo, "{said:?}");
        assert!(
            *width + 4.0 <= strip::photo_width(10.0, strip::PHOTO),
            "{width}"
        );
    }
    // Hidden edge to edge too.
    look.set_ratings(UiRatingsAndFlagsDisplay::Hidden);
    settle();
    assert!(marks(&app).is_empty(), "{:?}", marks(&app));
}

/// A stack's control shows wherever the ratings are: on the tile's
/// line below the photo, and on the picture's corner when there is no
/// line, with the ratings on the photo, hidden, or edge to edge.
#[test]
fn a_stacks_control_shows_wherever_the_ratings_are() {
    let app = strip(3);
    cells::set_rows(
        &app,
        (0..3)
            .map(|i| Thumb {
                name: "IMG_0000.CR3".into(),
                image: slint::Image::default(),
                stack: if i == 0 { 3 } else { 0 },
                stack_place: if i == 0 { 1 } else { 0 },
                ..Default::default()
            })
            .collect(),
    );
    let (_state, _worker) = state_for(&app, folder(3));
    let look = app.global::<StripLook>();
    settle();
    assert_eq!(drawn(&app, "Filmstrip::cell-stack"), 1, "on the line");
    assert_eq!(drawn(&app, "Filmstrip::over-stack"), 0);
    for (tiling, ratings) in [
        (Tiling::Shaped, UiRatingsAndFlagsDisplay::Photo),
        (Tiling::Shaped, UiRatingsAndFlagsDisplay::Hidden),
        (Tiling::Fitted, UiRatingsAndFlagsDisplay::Below),
        (Tiling::Fitted, UiRatingsAndFlagsDisplay::Hidden),
    ] {
        lay(&app, tiling);
        look.set_ratings(ratings);
        settle();
        assert_eq!(
            drawn(&app, "Filmstrip::over-stack"),
            1,
            "{tiling:?}, {ratings:?}"
        );
    }
}

/// Another look is another layout of the row: the selected frame
/// stays where it was on screen, as under a late shape.
#[test]
fn another_look_keeps_the_selected_frame_where_it_was() {
    let app = strip(200);
    let (state, _worker) = state_for(&app, folder(200));
    let look = app.global::<StripLook>();
    state.borrow_mut().current = Some(100);
    app.set_selected(100);
    crate::testing::press(&app, slint::platform::Key::Shift);
    settle();
    let at = |app: &App| cells::strip_layout(app).place(100).unwrap().0 - app.get_strip_scroll();
    let was = at(&app);
    assert!(app.get_strip_scroll() > 0.0);
    assert!(was > 0.0 && was < app.get_strip_view(), "{was}");
    lay(&app, Tiling::Fitted);
    settle();
    assert_eq!(at(&app), was, "to fitted");
    lay(&app, Tiling::Shaped);
    look.set_names(false);
    settle();
    assert_eq!(at(&app), was, "back to tiles");
}

/// A right-click on the strip's bar lists the three layouts, what a
/// cell may show, with where a rating shows in a submenu, and the way
/// to shut the strip. Edge-to-edge greys File names off and Below the
/// photo, and the tiles get both back as they were chosen.
#[test]
fn the_bars_menu_chooses_the_look() {
    let app = strip(6);
    let (_state, _worker) = state_for(&app, folder(6));
    let look = app.global::<StripLook>();
    settle();
    let open = |app: &App| {
        let bar = ElementHandle::find_by_element_id(app, "StripBar::summary")
            .next()
            .expect("the bar's count");
        let (at, size) = (bar.absolute_position(), bar.size());
        crate::testing::click_with(
            app,
            PointerEventButton::Right,
            at.x + size.width - 4.0,
            at.y + size.height / 2.0,
        );
    };
    // The rows up, by name: checked and enabled.
    let said = |app: &App| {
        crate::testing::menu_entries(app)
            .iter()
            .filter(|e| e.size().width > 0.0)
            .map(|e| {
                (
                    e.accessible_label().unwrap_or_default().to_string(),
                    e.accessible_checked().unwrap_or(false),
                    e.accessible_enabled().unwrap_or(true),
                )
            })
            .collect::<Vec<_>>()
    };
    let pick = |app: &App, name: &str| {
        crate::testing::menu_entries(app)
            .into_iter()
            .find(|e| e.size().width > 0.0 && e.accessible_label().as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no {name:?} in {:?}", said(app)))
            .invoke_accessible_default_action();
        settle();
    };
    // A place for the ratings: the bar's menu, its submenu, the row.
    let place = |app: &App, name: &str| {
        open(app);
        pick(app, "Ratings and flags");
        pick(app, name);
    };
    let row = |name: &str, checked: bool, enabled: bool| (name.to_string(), checked, enabled);
    open(&app);
    assert_eq!(
        said(&app),
        vec![
            row("Fixed-width tiles", false, true),
            row("Flexible-width tiles", true, true),
            row("Edge-to-edge", false, true),
            row("File names", true, true),
            row("Ratings and flags", false, true),
            row("Edit badges", true, true),
            row("Divider lines", true, true),
            row("Hide filmstrip", false, true),
        ]
    );
    pick(&app, "Ratings and flags");
    let places = |app: &App| {
        said(app)
            .into_iter()
            .filter(|(n, ..)| ["Below the frame", "On the frame", "Hidden"].contains(&n.as_str()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        places(&app),
        vec![
            row("Below the frame", true, true),
            row("On the frame", false, true),
            row("Hidden", false, true),
        ]
    );
    pick(&app, "On the frame");
    assert_eq!(look.get_ratings(), UiRatingsAndFlagsDisplay::Photo);
    assert_eq!(
        super::look(&app),
        strip::Look::new(Tiling::Shaped, true, false)
    );
    place(&app, "Hidden");
    assert_eq!(look.get_ratings(), UiRatingsAndFlagsDisplay::Hidden);
    place(&app, "Below the frame");
    assert_eq!(super::look(&app), strip::Look::default());
    open(&app);
    pick(&app, "Fixed-width tiles");
    assert_eq!(
        super::look(&app),
        strip::Look::new(Tiling::Even, true, true)
    );
    open(&app);
    pick(&app, "Edge-to-edge");
    assert!(look.get_fitted());
    assert_eq!(super::look(&app), strip::Look::fitted());
    open(&app);
    let rows = said(&app);
    // Edge-to-edge has no names and no line below: off and greyed,
    // whatever the tiles' choice, and a rating reads on the photo.
    assert!(rows.contains(&row("File names", false, false)), "{rows:?}");
    pick(&app, "Ratings and flags");
    assert_eq!(
        places(&app),
        vec![
            row("Below the frame", false, false),
            row("On the frame", true, true),
            row("Hidden", false, true),
        ]
    );
    pick(&app, "Hidden");
    assert_eq!(look.get_ratings(), UiRatingsAndFlagsDisplay::Hidden);
    open(&app);
    pick(&app, "Edit badges");
    assert!(!look.get_marks());
    assert!(look.get_fitted());
    open(&app);
    pick(&app, "Divider lines");
    assert!(!look.get_dividers());
    assert_eq!(
        super::look(&app),
        strip::Look::fitted().with_dividers(false)
    );
    // Back in tiles the name's line is as it was chosen, and the
    // ratings stay hidden.
    open(&app);
    pick(&app, "Flexible-width tiles");
    open(&app);
    let rows = said(&app);
    assert!(rows.contains(&row("File names", true, true)), "{rows:?}");
    assert_eq!(look.get_ratings(), UiRatingsAndFlagsDisplay::Hidden);
}

/// A Mac's Control+click on the bar opens the filmstrip's menu, as a
/// right-click does, and is a plain click where the setting is off.
#[test]
fn a_control_click_on_the_bar_opens_the_filmstrips_menu() {
    let app = strip(6);
    let (_state, _worker) = state_for(&app, folder(6));
    settle();
    let bar = ElementHandle::find_by_element_id(&app, "StripBar::summary")
        .next()
        .expect("the bar's count");
    let (x, y) = (
        bar.absolute_position().x + bar.size().width - 4.0,
        bar.absolute_position().y + bar.size().height / 2.0,
    );
    let meta = slint::platform::Key::Meta;
    let control_click = |app: &App| {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: meta.into() });
        crate::testing::click(app, x, y);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: meta.into() });
        settle();
    };
    let menu_up = |app: &App| {
        crate::testing::menu_entries(app).iter().any(|e| {
            e.size().width > 0.0
                && e.accessible_label().as_deref() == Some(crate::tr!("Fixed-width tiles").as_str())
        })
    };
    // What `install` sets on a Mac, set here on any platform.
    app.set_ctrl_click_menu(true);
    control_click(&app);
    assert!(menu_up(&app), "the menu opens");
    crate::testing::press(&app, slint::platform::Key::Escape);
    settle();
    app.set_ctrl_click_menu(false);
    control_click(&app);
    assert!(!menu_up(&app), "a plain click opens nothing");
}

/// Right-clicking a filmstrip thumbnail includes the Filmstrip submenu
/// in the frame menu so layout and display options are reachable there.
#[test]
fn a_thumbnail_right_click_offers_the_filmstrip_submenu() {
    let app = strip(4);
    let (_state, _worker) = state_for(&app, folder(4));
    settle();
    let cell = ElementHandle::find_by_element_id(&app, "Filmstrip::cell")
        .next()
        .expect("a filmstrip cell");
    let (at, size) = (cell.absolute_position(), cell.size());
    crate::testing::click_with(
        &app,
        PointerEventButton::Right,
        at.x + size.width / 2.0,
        at.y + size.height / 2.0,
    );
    let labels: Vec<String> = crate::testing::menu_entries(&app)
        .iter()
        .map(|e| e.accessible_label().unwrap_or_default().to_string())
        .collect();
    assert!(
        labels.iter().any(|l| l == "Filmstrip"),
        "expected Filmstrip submenu in {labels:?}"
    );
}
