use i_slint_backend_testing::ElementHandle;
use slint::platform::PointerEventButton;

use super::*;
use crate::look::RatingsAndFlagsDisplay;
use crate::testing::{folder, press, state_for, window};
use crate::{RatingsAndFlagsDisplay as UiRatingsAndFlagsDisplay, Thumb, cells};

/// A window 1500 wide with the grid open over `count` frames, the first
/// selected.
fn sheet(count: usize) -> (App, Rc<Shared>) {
    let app = window(count);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(count));
    state.borrow_mut().current = Some(0);
    app.set_selected(0);
    press(&app, "g");
    settle();
    (app, state)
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

/// How many of `id` the window has made. A cell's stars and flag take no
/// width while they show none, so the bottom line is counted this way.
fn made(app: &App, id: &str) -> usize {
    ElementHandle::find_by_element_id(app, id).count()
}

/// Where frame `i`'s row starts, as the window's cells ask.
fn row_top(app: &App, i: i32) -> f32 {
    let cell = app.get_tile_cell();
    app.invoke_grid_place(
        i,
        cell,
        grid::columns(app.get_grid_w(), cell),
        slint::ModelRc::default(),
        app.get_grid_label(),
        crate::panel::browser::grid_shape(app),
    )
    .y
}

/// The rows are as tall as the lines the look shows: each line put away
/// gives its height back to every row, and the saved look is the one
/// read back.
#[test]
fn the_rows_are_as_tall_as_the_look_needs() {
    let (app, _state) = sheet(60);
    assert_eq!(look(&app), grid::Look::default());
    assert_eq!(app.get_grid_label(), grid::LABEL);
    let cols = grid::columns(app.get_grid_w(), 176.0);
    let pitch = |app: &App| row_top(app, cols) - row_top(app, 0);
    assert_eq!(pitch(&app), 176.0 + grid::LABEL + grid::GAP);
    let kept = settings::GridLook {
        names: false,
        ratings: RatingsAndFlagsDisplay::Below,
        marks: false,
        dividers: true,
    };
    show(&app, kept);
    settle();
    assert_eq!(chosen(&app), kept);
    assert_eq!(
        look(&app),
        grid::Look {
            names: false,
            ratings: true
        }
    );
    assert_eq!(pitch(&app), 176.0 + grid::RATING_LINE + grid::GAP);
    for ratings in [
        RatingsAndFlagsDisplay::Photo,
        RatingsAndFlagsDisplay::Hidden,
    ] {
        show(&app, settings::GridLook { ratings, ..kept });
        settle();
        assert_eq!(app.get_grid_label(), 0.0, "{ratings:?}");
        assert_eq!(pitch(&app), 176.0 + grid::GAP, "{ratings:?}");
    }
    show(&app, settings::GridLook::default());
    settle();
    assert_eq!(pitch(&app), 176.0 + grid::LABEL + grid::GAP);
}

/// The lightbox's tiles fill the room of both lines whatever the grid
/// shows, so its rows do not follow the look.
#[test]
fn the_lightbox_keeps_its_rows() {
    let (app, _state) = sheet(60);
    let global = app.global::<GridLook>();
    global.set_names(false);
    global.set_ratings(UiRatingsAndFlagsDisplay::Hidden);
    settle();
    assert_eq!(app.get_grid_label(), 0.0);
    app.set_lightbox(true);
    settle();
    assert_eq!(app.get_grid_label(), grid::LABEL);
}

/// A cell draws the lines its look has and no others.
#[test]
fn a_cell_draws_the_lines_its_look_has() {
    let (app, _state) = sheet(12);
    let global = app.global::<GridLook>();
    assert_eq!(drawn(&app, "GridSheet::cell"), 12);
    assert_eq!(drawn(&app, "GridSheet::cell-name"), 12);
    assert_eq!(made(&app, "GridSheet::cell-stars"), 12);
    let height = |app: &App| {
        ElementHandle::find_by_element_id(app, "GridSheet::cell")
            .next()
            .expect("a cell")
            .size()
            .height
    };
    assert_eq!(height(&app), 176.0 + grid::LABEL);
    global.set_names(false);
    settle();
    assert_eq!(drawn(&app, "GridSheet::cell-name"), 0);
    assert_eq!(made(&app, "GridSheet::cell-stars"), 12);
    assert_eq!(height(&app), 176.0 + grid::RATING_LINE);
    global.set_ratings(UiRatingsAndFlagsDisplay::Hidden);
    settle();
    assert_eq!(made(&app, "GridSheet::cell-stars"), 0);
    assert_eq!(made(&app, "GridSheet::cell-flag"), 0);
    assert_eq!(drawn(&app, "GridSheet::cell"), 12);
    assert_eq!(height(&app), 176.0);
}

/// Frames for the cells' marks: the second rated and picked, the first
/// the top of a stack, the third edited.
fn marked(app: &App) {
    cells::set_rows(
        app,
        (0..6)
            .map(|i| Thumb {
                name: "IMG_0000.CR3".into(),
                image: slint::Image::default(),
                rating: if i == 1 { 4 } else { 0 },
                flag: if i == 1 { 1 } else { 0 },
                stack: if i == 0 { 3 } else { 0 },
                stack_place: if i == 0 { 1 } else { 0 },
                edited: i == 2,
                ..Default::default()
            })
            .collect(),
    );
}

/// A rating and a flag show where the look puts them: on the line
/// below the picture, as one badge on the picture's foot, or nowhere.
#[test]
fn a_rating_shows_where_the_look_puts_it() {
    let (app, _state) = sheet(6);
    marked(&app);
    settle();
    let global = app.global::<GridLook>();
    let badges = |app: &App| {
        ElementHandle::find_by_element_id(app, "GridSheet::over-marks")
            .filter(|e| e.size().width > 0.0)
            .map(|e| e.accessible_label().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    assert!(badges(&app).is_empty(), "the line below holds them");
    global.set_ratings(UiRatingsAndFlagsDisplay::Hidden);
    settle();
    assert!(badges(&app).is_empty(), "{:?}", badges(&app));
    global.set_ratings(UiRatingsAndFlagsDisplay::Photo);
    settle();
    assert_eq!(badges(&app), vec!["4 stars, pick".to_string()]);
}

/// A stack's control shows wherever the ratings are: on the line below
/// the picture, and on the picture's foot when there is no line.
#[test]
fn a_stacks_control_shows_wherever_the_ratings_are() {
    let (app, _state) = sheet(6);
    marked(&app);
    settle();
    let global = app.global::<GridLook>();
    assert_eq!(drawn(&app, "GridSheet::cell-stack"), 1, "on the line");
    assert_eq!(drawn(&app, "GridSheet::over-stack"), 0);
    for ratings in [
        UiRatingsAndFlagsDisplay::Photo,
        UiRatingsAndFlagsDisplay::Hidden,
    ] {
        global.set_ratings(ratings);
        settle();
        assert_eq!(drawn(&app, "GridSheet::cell-stack"), 0, "{ratings:?}");
        assert_eq!(drawn(&app, "GridSheet::over-stack"), 1, "{ratings:?}");
    }
}

/// Edit badges show on a picture's corner until the look hides them.
#[test]
fn edit_badges_follow_the_look() {
    let (app, _state) = sheet(6);
    marked(&app);
    settle();
    // A cell's marks keep their element while hidden. Their tip is made
    // only while they show.
    assert_eq!(drawn(&app, "GridSheet::marks-tip"), 1);
    app.global::<GridLook>().set_marks(false);
    settle();
    assert_eq!(drawn(&app, "GridSheet::marks-tip"), 0);
}

/// Divider lines box each cell: a line down the middle of the gap on
/// every side, shared with the neighbor's, and the selection's and the
/// hover's grounds square-cornered inside them. The rows keep their
/// pitch.
#[test]
fn divider_lines_box_each_cell() {
    let (app, _state) = sheet(12);
    let size = |id: &str| {
        let e = ElementHandle::find_by_element_id(&app, id).next().unwrap();
        (e.size().width, e.size().height)
    };
    let at = |id: &str, n: usize| {
        let e = ElementHandle::find_by_element_id(&app, id).nth(n).unwrap();
        e.absolute_position().x
    };
    let tall = 176.0 + grid::LABEL;
    assert_eq!(made(&app, "GridSheet::rule"), 0);
    assert_eq!(size("GridSheet::veil"), (176.0, tall));
    assert_eq!(size("GridSheet::set-veil"), (176.0, tall));
    let top = row_top(&app, grid::columns(app.get_grid_w(), 176.0));
    app.global::<GridLook>().set_dividers(true);
    settle();
    assert_eq!(drawn(&app, "GridSheet::rule"), 12);
    assert_eq!(
        size("GridSheet::rule"),
        (176.0 + grid::GAP + 1.0, tall + grid::GAP + 1.0)
    );
    // A box ends on the line the next one starts on.
    assert_eq!(
        at("GridSheet::rule", 0) + 176.0 + grid::GAP,
        at("GridSheet::rule", 1)
    );
    // Each ground is the room inside the lines.
    for ground in ["GridSheet::veil", "GridSheet::set-veil"] {
        assert_eq!(
            size(ground),
            (176.0 + grid::GAP - 1.0, tall + grid::GAP - 1.0)
        );
        assert_eq!(at(ground, 0), at("GridSheet::rule", 0) + 1.0);
    }
    assert_eq!(row_top(&app, grid::columns(app.get_grid_w(), 176.0)), top);
    // The lightbox has no lines.
    app.set_lightbox(true);
    settle();
    assert_eq!(made(&app, "GridSheet::rule"), 0);
}

/// A sheet at its end stays at its end as its rows shrink and grow, and
/// with the selected frame off screen the first row on screen is the one
/// held.
#[test]
fn another_look_holds_the_end_and_the_first_row_on_screen() {
    let (app, _state) = sheet(400);
    let global = app.global::<GridLook>();
    let cols = grid::columns(app.get_grid_w(), 176.0);
    let end = |app: &App| {
        cells::layout(
            app,
            176.0,
            cols,
            400,
            &[],
            app.get_grid_label(),
            crate::panel::browser::grid_shape(app),
        )
        .max_scroll(app.get_grid_h(), 0.0)
    };
    app.invoke_scroll_by(end(&app));
    settle();
    assert_eq!(app.get_grid_scroll(), end(&app));
    for names in [false, true] {
        global.set_names(names);
        settle();
        assert_eq!(app.get_grid_scroll(), end(&app), "names {names}");
    }
    // Mid-sheet, the selected frame (the first) far above the window.
    app.invoke_scroll_by(-app.get_grid_scroll() / 2.0);
    settle();
    let scroll = app.get_grid_scroll();
    let first = (0..400)
        .step_by(cols as usize)
        .find(|&i| row_top(&app, i) + grid::PAD + 176.0 + grid::LABEL > scroll)
        .unwrap();
    let was = row_top(&app, first) - scroll;
    global.set_names(false);
    settle();
    assert_ne!(app.get_grid_scroll(), scroll);
    assert_eq!(row_top(&app, first) - app.get_grid_scroll(), was);
}

/// Settings has the same choices: Library's rows set the grid's look,
/// and the Filmstrip page's rows set the filmstrip's, where
/// Edge-to-edge disables File names.
#[test]
fn the_settings_rows_set_each_look() {
    let (app, _state) = sheet(12);
    let part = |id: &str| {
        ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("no {id}"))
    };
    let flip = |id: &str| {
        let (at, size) = crate::testing::toggle_parts(&part(id)).switch;
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle();
    };
    // Opens the page's Ratings and flags choice, the button on that row,
    // and takes one of its entries.
    let choose = |name: &str| {
        let row = part("ThumbLookRows::ratings-row");
        let (top, foot) = (
            row.absolute_position().y,
            row.absolute_position().y + row.size().height,
        );
        ElementHandle::find_by_element_id(&app, "ChoiceRow::button")
            .find(|b| (top..foot).contains(&b.absolute_position().y))
            .expect("the row's button")
            .invoke_accessible_default_action();
        settle();
        pick(&app, name);
    };
    app.set_settings_category("Library".into());
    app.invoke_settings_asked();
    settle();
    let global = app.global::<GridLook>();
    // Each row asks for the look to be kept.
    let kept = Rc::new(Cell::new(0));
    global.on_chosen({
        let kept = kept.clone();
        move || kept.set(kept.get() + 1)
    });
    flip("SettingsSheet::grid-dividers-toggle");
    assert!(global.get_dividers());
    flip("ThumbLookRows::names-toggle");
    assert!(!global.get_names());
    flip("ThumbLookRows::marks-toggle");
    assert!(!global.get_marks());
    choose("On the frame");
    assert_eq!(global.get_ratings(), UiRatingsAndFlagsDisplay::Photo);
    assert_eq!(kept.get(), 4);
    // The filmstrip's look is its own.
    let strip = app.global::<crate::StripLook>();
    assert!(strip.get_names() && strip.get_marks());
    assert_eq!(strip.get_ratings(), UiRatingsAndFlagsDisplay::Below);

    app.set_settings_category("Filmstrip".into());
    settle();
    flip("ThumbLookRows::names-toggle");
    assert!(!strip.get_names());
    assert!(!global.get_names(), "the grid's stays as it was set");
    choose("Hidden");
    assert_eq!(strip.get_ratings(), UiRatingsAndFlagsDisplay::Hidden);
    assert_eq!(global.get_ratings(), UiRatingsAndFlagsDisplay::Photo);
    strip.set_names(true);
    strip.set_tiling(crate::StripTiling::Fitted);
    settle();
    assert_eq!(
        part("ThumbLookRows::names-toggle").accessible_enabled(),
        Some(false)
    );
    flip("ThumbLookRows::names-toggle");
    assert!(strip.get_names(), "a disabled switch changes nothing");
}

/// A line shown or hidden moves every row: the selected frame's row
/// stays where it was on screen, and a sheet at its top stays there.
#[test]
fn another_look_keeps_the_selected_frame_where_it_was() {
    let (app, state) = sheet(400);
    let global = app.global::<GridLook>();
    global.set_names(false);
    settle();
    assert_eq!(app.get_grid_scroll(), 0.0, "at its top");
    global.set_names(true);
    settle();
    // The frame on the twentieth row, shown, then wheeled a little so
    // its row is neither at the sheet's top nor its foot.
    let cols = grid::columns(app.get_grid_w(), 176.0);
    let frame = 20 * cols + 2;
    state.borrow_mut().current = Some(frame as usize);
    app.set_selected(frame);
    settle();
    app.invoke_scroll_by(200.0);
    settle();
    let on_screen = |app: &App| row_top(app, frame) - app.get_grid_scroll();
    let was = on_screen(&app);
    assert!(was > 0.0 && was < app.get_grid_h() - 300.0, "{was}");
    for change in 0..4 {
        match change {
            0 => global.set_names(false),
            1 => global.set_ratings(UiRatingsAndFlagsDisplay::Photo),
            2 => global.set_names(true),
            _ => global.set_ratings(UiRatingsAndFlagsDisplay::Below),
        }
        settle();
        assert_eq!(on_screen(&app), was, "change {change}");
    }
}

/// The rows up in the frame menu, by name: checked and enabled.
fn said(app: &App) -> Vec<(String, bool, bool)> {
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
        .collect()
}

fn pick(app: &App, name: &str) {
    crate::testing::menu_entries(app)
        .into_iter()
        .find(|e| e.size().width > 0.0 && e.accessible_label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name:?} in {:?}", said(app)))
        .invoke_accessible_default_action();
    settle();
}

/// A right-click on a cell of the grid.
fn open_menu(app: &App) {
    let cell = ElementHandle::find_by_element_id(app, "GridSheet::cell")
        .next()
        .expect("a cell of the grid");
    let (at, size) = (cell.absolute_position(), cell.size());
    crate::testing::click_with(
        app,
        PointerEventButton::Right,
        at.x + size.width / 2.0,
        at.y + size.height / 2.0,
    );
    settle();
}

/// A right-click on a cell of the grid offers the grid's options, each
/// set by its row, and not the filmstrip's. A lightbox tile's menu has
/// neither.
#[test]
fn a_cells_menu_sets_the_grids_look() {
    let (app, _state) = sheet(12);
    let global = app.global::<GridLook>();
    let row = |name: &str, checked: bool| (name.to_string(), checked, true);
    open_menu(&app);
    assert!(
        said(&app).iter().all(|(n, ..)| n != "Filmstrip"),
        "{:?}",
        said(&app)
    );
    pick(&app, "Grid options");
    let rows = said(&app);
    for wanted in [row("File names", true), row("Edit badges", true)] {
        assert!(rows.contains(&wanted), "{wanted:?} in {rows:?}");
    }
    pick(&app, "File names");
    assert!(!global.get_names());
    open_menu(&app);
    pick(&app, "Grid options");
    assert!(said(&app).contains(&row("File names", false)));
    pick(&app, "Ratings and flags");
    assert!(said(&app).contains(&row("Below the frame", true)));
    pick(&app, "On the frame");
    assert_eq!(global.get_ratings(), UiRatingsAndFlagsDisplay::Photo);
    open_menu(&app);
    pick(&app, "Grid options");
    pick(&app, "Edit badges");
    assert!(!global.get_marks());
    open_menu(&app);
    pick(&app, "Grid options");
    pick(&app, "Divider lines");
    assert!(global.get_dividers());
    assert_eq!(
        chosen(&app),
        settings::GridLook {
            names: false,
            ratings: RatingsAndFlagsDisplay::Photo,
            marks: false,
            dividers: true,
        }
    );
    // The filmstrip's look is its own.
    let strip = app.global::<crate::StripLook>();
    assert!(strip.get_names() && strip.get_marks());
    assert_eq!(strip.get_ratings(), UiRatingsAndFlagsDisplay::Below);
    app.set_lightbox(true);
    settle();
    open_menu(&app);
    let rows = said(&app);
    assert!(!rows.is_empty());
    assert!(
        rows.iter()
            .all(|(n, ..)| n != "Grid options" && n != "Filmstrip"),
        "{rows:?}"
    );
}
