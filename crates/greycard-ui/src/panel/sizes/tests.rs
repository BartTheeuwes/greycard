use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;

use super::*;
use crate::testing::{click, drag, settle, window};

const W: f32 = 1500.0;
const H: f32 = 900.0;

fn sized(app: &App, w: f32, h: f32) {
    app.window().set_size(slint::LogicalSize::new(w, h));
    settle(app);
    settle(app);
}

fn loupe() -> App {
    let app = window(40);
    sized(&app, W, H);
    crate::panes::set_library_right_away(&app, false);
    app
}

/// An element's left, top, width, and height in the window; none
/// when it is not there.
fn at(app: &App, id: &str) -> Option<(f32, f32, f32, f32)> {
    ElementHandle::find_by_element_id(app, &format!("App::{id}"))
        .next()
        .map(|e| {
            let (p, s) = (e.absolute_position(), e.size());
            (p.x, p.y, s.width, s.height)
        })
}

/// A point on a drag edge's line: 100 px down a pane's, clear of
/// the arrow at the viewport's middle, and 700 along the strip's.
fn edge(app: &App, id: &str) -> (f32, f32) {
    let (x, y, w, h) = at(app, id).unwrap_or_else(|| panic!("{id}"));
    if w > h {
        (700.0, y + h / 2.0)
    } else {
        (x + w / 2.0, y + 100.0)
    }
}

/// The pane's line an edge runs along: the left pane's right, the
/// panel's left, the strip's top.
fn line(app: &App, id: &str) -> f32 {
    let (x, y, w, h) = at(app, id).unwrap_or_else(|| panic!("{id}"));
    match id {
        "left-edge" => x + w,
        "right-edge" => x,
        _ => {
            assert!(w > h);
            y
        }
    }
}

fn drag_by(app: &App, id: &str, dx: f32, dy: f32) {
    let (x, y) = edge(app, id);
    drag(
        app,
        &[(x, y), (x + dx / 2.0, y + dy / 2.0), (x + dx, y + dy)],
    );
    settle(app);
}

fn double_click(app: &App, id: &str) {
    let (x, y) = edge(app, id);
    click(app, x, y);
    click(app, x, y);
    settle(app);
}

/// The viewport's width and height, logical pixels.
fn view(app: &App) -> (f32, f32) {
    let (_, _, w, h) = at(app, "view").expect("the viewport");
    (w, h)
}

#[test]
fn the_defaults_are_the_windows() {
    let app = loupe();
    let el = app.get_edge_l();
    let er = app.get_edge_r();
    assert_eq!(app.get_left_size(), LEFT);
    assert_eq!(app.get_right_size(), RIGHT);
    assert_eq!(app.get_strip_size(), crate::strip::PHOTO);
    assert_eq!(app.get_strip_photo(), crate::strip::PHOTO);
    // The edges sit inside the panes, along their lines.
    assert_eq!(line(&app, "left-edge"), el + LEFT);
    assert_eq!(line(&app, "right-edge"), W - er - RIGHT);
    assert_eq!(line(&app, "strip-edge"), H - app.get_strip_room());
    assert_eq!(view(&app).0, W - el - er - LEFT - RIGHT);
}

#[test]
fn the_left_edge_drags_the_pane_within_its_range() {
    let app = loupe();
    let el = app.get_edge_l();
    let (vw, vh) = view(&app);
    drag_by(&app, "left-edge", 60.0, 0.0);
    assert_eq!(app.get_left_size(), 300.0);
    assert_eq!(line(&app, "left-edge"), el + 300.0);
    // The viewport gives what the pane took, and its height stays.
    assert_eq!(view(&app), (vw - 60.0, vh));
    // Past a third of the window: held there.
    drag_by(&app, "left-edge", 600.0, 0.0);
    assert_eq!(app.get_left_size(), W / 3.0);
    // Under the floor: held there.
    drag_by(&app, "left-edge", -600.0, 0.0);
    assert_eq!(app.get_left_size(), 200.0);
    // A double-click goes back to the default.
    double_click(&app, "left-edge");
    assert_eq!(app.get_left_size(), LEFT);
    assert_eq!(view(&app), (vw, vh));
}

#[test]
fn the_left_edge_drags_over_the_grid_too() {
    let app = loupe();
    crate::panes::set_library_right_away(&app, true);
    app.set_grid_open(true);
    settle(&app);
    assert!(
        at(&app, "right-edge").is_none(),
        "the grid covers the panel"
    );
    assert!(
        at(&app, "strip-edge").is_some(),
        "the strip stays under the grid"
    );
    drag_by(&app, "left-edge", 40.0, 0.0);
    assert_eq!(app.get_left_size(), 280.0);
}

#[test]
fn the_develop_panels_edge_drags_it_within_its_range() {
    let app = loupe();
    let er = app.get_edge_r();
    let (vw, _) = view(&app);
    drag_by(&app, "right-edge", -100.0, 0.0);
    assert_eq!(app.get_right_size(), RIGHT + 100.0);
    assert_eq!(line(&app, "right-edge"), W - er - RIGHT - 100.0);
    assert_eq!(view(&app).0, vw - 100.0);
    drag_by(&app, "right-edge", -600.0, 0.0);
    assert_eq!(app.get_right_size(), W / 3.0);
    drag_by(&app, "right-edge", 600.0, 0.0);
    assert_eq!(app.get_right_size(), 280.0);
    double_click(&app, "right-edge");
    assert_eq!(app.get_right_size(), RIGHT);
}

#[test]
fn the_strips_edge_drags_its_pictures_height_within_its_range() {
    let app = loupe();
    let (vw, vh) = view(&app);
    let strip_h = app.get_strip_h();
    drag_by(&app, "strip-edge", 0.0, -60.0);
    assert_eq!(app.get_strip_size(), crate::strip::PHOTO + 60.0);
    assert_eq!(app.get_strip_photo(), crate::strip::PHOTO + 60.0);
    assert_eq!(app.get_strip_h(), strip_h + 60.0);
    assert_eq!(view(&app), (vw, vh - 60.0));
    let layout = crate::cells::strip_layout(&app);
    let (_, width) = layout.place(0).unwrap();
    assert_eq!(
        width,
        crate::strip::cell_width(0.0, crate::strip::PHOTO + 60.0)
    );
    // The ceiling: the whole strip a third of the window's height.
    drag_by(&app, "strip-edge", 0.0, -900.0);
    assert!(
        (app.get_strip_h() - H / 3.0).abs() < 0.01,
        "{}",
        app.get_strip_h()
    );
    // The floor.
    drag_by(&app, "strip-edge", 0.0, 900.0);
    assert_eq!(app.get_strip_size(), crate::strip::LEAST_PHOTO);
    double_click(&app, "strip-edge");
    assert_eq!(app.get_strip_size(), crate::strip::PHOTO);
    assert_eq!(app.get_strip_h(), strip_h);
}

/// A window made shorter or narrower holds each size to its new
/// ceiling, never under the default, and gives it back as it grows.
#[test]
fn a_smaller_window_holds_the_sizes_to_its_ceilings() {
    let app = loupe();
    let el = app.get_edge_l();
    let er = app.get_edge_r();
    app.set_left_size(480.0);
    app.set_right_size(480.0);
    app.set_strip_size(200.0);
    settle(&app);
    assert_eq!(line(&app, "left-edge"), el + 480.0);
    sized(&app, 900.0, 600.0);
    assert_eq!(line(&app, "left-edge"), el + 300.0);
    assert_eq!(line(&app, "right-edge"), 900.0 - er - RIGHT);
    // The strip a third of the window's height.
    assert!(
        (app.get_strip_h() - 200.0).abs() < 0.01,
        "{}",
        app.get_strip_h()
    );
    assert!(app.get_strip_photo() < 200.0);
    // A third of 360 is short of the default strip: the default.
    sized(&app, 900.0, 360.0);
    assert_eq!(app.get_strip_photo(), crate::strip::PHOTO);
    sized(&app, W, H);
    assert_eq!(line(&app, "left-edge"), el + 480.0);
    assert_eq!(line(&app, "right-edge"), W - er - 480.0);
    assert_eq!(app.get_strip_photo(), 200.0);
}

#[test]
fn the_sizes_are_kept_and_read_back_at_the_next_start() {
    let app = loupe();
    assert_eq!(
        (left(&app), right(&app), strip(&app)),
        (None, None, None),
        "nothing written for a size never dragged"
    );
    drag_by(&app, "left-edge", 50.0, 0.0);
    drag_by(&app, "strip-edge", 0.0, -30.0);
    let kept = crate::panel::startup::remember(&app);
    assert_eq!(kept.left_width, Some(290.0));
    assert_eq!(kept.right_width, None);
    assert_eq!(kept.strip_photo, Some(crate::strip::PHOTO + 30.0));
    // Through the file's own text.
    let text = serde_json::to_string(&kept).unwrap();
    assert!(!text.contains("right_width"), "{text}");
    let read_back: Settings = serde_json::from_str(&text).unwrap();
    let next = loupe();
    show(&next, &read_back);
    settle(&next);
    assert_eq!(line(&next, "left-edge"), next.get_edge_l() + 290.0);
    assert_eq!(next.get_right_size(), RIGHT);
    assert_eq!(next.get_strip_photo(), crate::strip::PHOTO + 30.0);
}

#[test]
fn a_hidden_pane_comes_back_at_its_size() {
    let app = loupe();
    let el = app.get_edge_l();
    let er = app.get_edge_r();
    drag_by(&app, "left-edge", 70.0, 0.0);
    drag_by(&app, "right-edge", -70.0, 0.0);
    drag_by(&app, "strip-edge", 0.0, -40.0);
    let strip_h = app.get_strip_h();
    app.set_left_hidden(true);
    app.set_right_hidden(true);
    app.set_strip_hidden(true);
    settle(&app);
    for id in ["left-edge", "right-edge", "strip-edge"] {
        assert!(at(&app, id).is_none(), "{id} goes with its pane");
    }
    assert_eq!(view(&app).0, W - app.get_edge_l() - app.get_edge_r());
    app.set_left_hidden(false);
    app.set_right_hidden(false);
    app.set_strip_hidden(false);
    settle(&app);
    assert_eq!(line(&app, "left-edge"), el + LEFT + 70.0);
    assert_eq!(line(&app, "right-edge"), W - er - RIGHT - 70.0);
    assert_eq!(app.get_strip_h(), strip_h);
}

#[test]
fn the_lightbox_puts_sized_panes_away_and_back() {
    let app = loupe();
    let el = app.get_edge_l();
    let er = app.get_edge_r();
    drag_by(&app, "left-edge", 70.0, 0.0);
    drag_by(&app, "right-edge", -70.0, 0.0);
    drag_by(&app, "strip-edge", 0.0, -40.0);
    let strip_h = app.get_strip_h();
    app.invoke_lightbox_enter();
    settle(&app);
    assert!(app.get_left_hidden() && app.get_right_hidden() && app.get_strip_hidden());
    for id in ["left-edge", "right-edge", "strip-edge"] {
        assert!(at(&app, id).is_none(), "{id} away in the lightbox");
    }
    // The sizes kept through it.
    let kept = crate::panel::startup::remember(&app);
    assert_eq!(kept.left_width, Some(LEFT + 70.0));
    app.invoke_lightbox_leave();
    app.set_grid_open(false);
    settle(&app);
    assert_eq!(line(&app, "left-edge"), el + LEFT + 70.0);
    assert_eq!(line(&app, "right-edge"), W - er - RIGHT - 70.0);
    assert_eq!(app.get_strip_h(), strip_h);
}

/// A drag on any edge leaves the picture where it was: the point of
/// it at the viewport's middle and the zoom, fitted or not, as the
/// window's own resize does.
#[test]
fn the_picture_keeps_its_place() {
    for zoom in [0.0, 1.0] {
        let app = window(1);
        sized(&app, W, H);
        let (state, _worker) = crate::testing::retouch_state(&app);
        {
            let mut st = state.borrow_mut();
            st.develop.image_size = (6000, 4000);
            st.develop.center = (2500.0, 1800.0);
            st.develop.zoom = zoom;
        }
        let was = view(&app);
        drag_by(&app, "left-edge", 80.0, 0.0);
        drag_by(&app, "right-edge", -80.0, 0.0);
        drag_by(&app, "strip-edge", 0.0, -50.0);
        assert_eq!(view(&app), (was.0 - 160.0, was.1 - 50.0));
        let st = state.borrow();
        assert_eq!(st.develop.center, (2500.0, 1800.0), "zoom {zoom}");
        assert_eq!(st.develop.zoom, zoom);
    }
}

/// The panel's head keeps its height whether the open frame says
/// when it was shot or not, so stepping across frames does not move
/// the sections under the pointer.
#[test]
fn the_heads_shot_time_line_keeps_its_height_when_empty() {
    let app = loupe();
    settle(&app);
    let head = || {
        ElementHandle::find_by_element_type_name(&app, "PanelHead")
            .next()
            .map(|e| crate::testing::bounds_of(&e).1.height)
            .expect("the head")
    };
    app.set_shot_time("2026-03-14 10:41:55".into());
    settle(&app);
    let said = head();
    app.set_shot_time("".into());
    settle(&app);
    assert_eq!(head(), said);
}

/// The strip stays still about its selected frame as its edge is
/// dragged, from the first move on: the frame is whole on screen at
/// every step, and its left edge moves by no more than its own cell
/// grows. Far along the strip, and at its very end (End).
#[test]
fn the_strip_holds_its_selected_frame_as_its_edge_is_dragged() {
    use slint::platform::{PointerEventButton, WindowEvent};
    for selected in [60, 98] {
        let app = window(99);
        sized(&app, W, H);
        app.set_selected(selected);
        settle(&app);
        let at = |app: &App| {
            let (left, width) = crate::cells::strip_layout(app).place(selected).unwrap();
            (left - app.get_strip_scroll(), width)
        };
        let whole = |app: &App, (left, width): (f32, f32)| {
            assert!(
                left >= 0.0 && left + width <= app.get_strip_view() + 0.5,
                "frame {selected} whole: {left} {width} in {}",
                app.get_strip_view()
            );
        };
        let mut was = at(&app);
        assert!(app.get_strip_scroll() > 1000.0, "far along the strip");
        whole(&app, was);
        let (x, y) = edge(&app, "strip-edge");
        let event = |e: WindowEvent| app.window().dispatch_event(e);
        event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
        event(WindowEvent::PointerPressed {
            position: slint::LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
        for step in 1..=20 {
            event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y - 2.0 * step as f32),
            });
            slint::platform::update_timers_and_animations();
            let now = at(&app);
            whole(&app, now);
            assert!(
                (now.0 - was.0).abs() <= (now.1 - was.1) + 1.0,
                "frame {selected}, step {step}: {was:?} to {now:?}"
            );
            was = now;
        }
        event(WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(x, y - 40.0),
            button: PointerEventButton::Left,
        });
        settle(&app);
        assert_eq!(app.get_strip_photo(), crate::strip::PHOTO + 40.0);
    }
}

/// A picture made at the strip's old size that lands after a drag
/// made the strip taller is asked for again at the new size, once,
/// as one landing late on a grown grid is.
#[test]
fn a_late_picture_on_a_taller_strip_is_asked_for_again() {
    let app = loupe();
    let files = crate::testing::folder(40);
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    app.set_grid_open(false);
    settle(&app);
    drag_by(&app, "strip-edge", 0.0, -69.0);
    assert_eq!(state.borrow().views.thumb_want, 240);
    let (first, _) = state
        .borrow()
        .views
        .strip_shown
        .expect("the strip's frames");
    let row = first as usize;
    let late = crate::worker::Outcome::Thumbnail {
        index: row,
        frame: crate::versions::Key::file(files[row].clone()),
        size: 176,
        width: 2,
        height: 2,
        rgb: vec![0; 12],
        cached: false,
        seconds: 0.0,
        began: std::time::Instant::now(),
        picture: Default::default(),
    };
    let asked = |st: &crate::State| st.views.thumb_asked[row];
    assert!(asked(&state.borrow()) < 240);
    crate::panel::deliver::deliver(&app, late);
    assert_eq!(
        asked(&state.borrow()),
        240,
        "asked again at the strip's size"
    );
}

/// The strip asks the thumbnail pool for the long edge its row
/// needs: the default's at the default, larger as it grows, and
/// back down as it shrinks.
#[test]
fn a_taller_strip_asks_for_larger_pictures() {
    let app = loupe();
    let files = crate::testing::folder(40);
    let (state, _worker) = crate::testing::state_for(&app, files);
    app.set_grid_open(false);
    settle(&app);
    app.invoke_strip_range(0, 5);
    assert_eq!(state.borrow().views.thumb_want, crate::worker::THUMB_WIDTH);
    drag_by(&app, "strip-edge", 0.0, -69.0);
    assert_eq!(app.get_strip_photo(), 160.0);
    assert!(state.borrow().views.strip_shown.is_some());
    assert_eq!(state.borrow().views.thumb_want, 240);
    // The cells drawn are the taller ones.
    let rings: Vec<f32> = ElementHandle::find_by_element_id(&app, "Filmstrip::frame")
        .map(|e| e.size().height)
        .collect();
    assert!(!rings.is_empty());
    for h in rings {
        assert_eq!(h, 160.0 + 2.0 * crate::strip::RING);
    }
    double_click(&app, "strip-edge");
    assert_eq!(state.borrow().views.thumb_want, crate::worker::THUMB_WIDTH);
}

/// The label column's width at the default panel, and its cap.
const LEAST: f32 = 68.0;
const MOST: f32 = 116.0;
/// The panel width the column starts to grow from.
const FROM: f32 = 320.0;
/// The column at the panel's default width.
const REST: f32 = LEAST + RIGHT - FROM;
/// The gap between a slider's label and its track, and the room
/// its value has at the right.
const GAP: f32 = 8.0;
const VALUE: f32 = 60.0;

/// The part `part` (as `EditSlider::label-words`) of the slider `id`.
fn slider_part(app: &App, id: &str, part: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .find_map(|e| e.query_descendants().match_id(part).find_first())
        .unwrap_or_else(|| panic!("{id}'s {part}"))
}

/// The slider `id`'s label column and its track's width, as laid
/// out: from the label's left to the track, and from there to the
/// value field less the gap before it.
fn slider_parts(app: &App, id: &str) -> (f32, f32) {
    let (at, size) = crate::testing::by_id(app, id);
    let text = slider_part(app, id, "EditSlider::label-words");
    let field = slider_part(app, id, "EditSlider::field");
    let label = id;
    assert_eq!(text.absolute_position().x, at.x, "{label}");
    let column = text.size().width + GAP;
    let track = field.absolute_position().x - GAP - (at.x + column);
    // The field keeps its place at the row's right.
    assert_eq!(
        field.absolute_position().x,
        at.x + size.width - VALUE + GAP,
        "{label}"
    );
    (column, track)
}

fn right_at(app: &App, width: f32) {
    app.set_right_size(width);
    settle(app);
    settle(app);
}

/// The panel's label column is 68 px at its default width and
/// under; dragged wider, the labels take the extra first, up to the
/// cap, the tracks staying as they were, and only then do the tracks
/// grow. The sliders and the rows with a control share it.
#[test]
fn a_wider_panel_widens_the_labels_first() {
    let app = loupe();
    // The vignette is the Effects tab's.
    app.set_panel_tab("Effects".into());
    settle(&app);
    let column = |app: &App| app.global::<crate::LabelColumn>().get_width();
    assert_eq!(column(&app), REST);
    let (label, track) = slider_parts(&app, ROUNDNESS_SLIDER);
    assert_eq!(label, REST);
    // The narrowest panel gives the labels' extra back, then takes
    // its room from the tracks.
    right_at(&app, 280.0);
    assert_eq!(column(&app), LEAST);
    assert_eq!(slider_parts(&app, ROUNDNESS_SLIDER), (LEAST, track - 40.0));
    // Wider: the labels first.
    for (panel, label) in [(344.0, 92.0), (FROM + MOST - LEAST, MOST)] {
        right_at(&app, panel);
        assert_eq!(column(&app), label, "at {panel}");
        assert_eq!(
            slider_parts(&app, ROUNDNESS_SLIDER),
            (label, track),
            "at {panel}"
        );
        assert_eq!(
            slider_parts(&app, "GrainSection::size-slider"),
            (label, track),
            "at {panel}"
        );
    }
    // Past the cap, the tracks.
    right_at(&app, 420.0);
    assert_eq!(column(&app), MOST);
    let grown = 420.0 - FROM - (MOST - LEAST);
    assert_eq!(slider_parts(&app, ROUNDNESS_SLIDER), (MOST, track + grown));
    // As wide as the window lets it, a third of it.
    right_at(&app, W / 3.0);
    assert_eq!(column(&app), MOST);
    let grown = W / 3.0 - FROM - (MOST - LEAST);
    assert_eq!(slider_parts(&app, ROUNDNESS_SLIDER), (MOST, track + grown));
    // The Crop tab's rows with a control keep to the same column.
    app.set_panel_tab("Crop".into());
    settle(&app);
    let _ = crate::testing::by_id(&app, "CropSection::aspect-box");
    let aspect_words = |app: &App| {
        ElementHandle::find_by_element_id(app, "CropSection::aspect-words")
            .next()
            .expect("the Aspect label")
    };
    assert_eq!(aspect_words(&app).size().width, MOST);
    // Back to the default: as it was.
    right_at(&app, RIGHT);
    assert_eq!(column(&app), REST);
    assert_eq!(aspect_words(&app).size().width, REST);
}

/// "Roundness", the longest English slider label that the least
/// column cuts, is whole from a 324 px panel on, and so at the
/// panel's default: 62.6 px at the
/// panel's type in Noto Sans, the Linux default (Segoe UI and San
/// Francisco set it narrower), in a column 72 px wide less the gap.
#[test]
fn roundness_is_whole_from_a_324_px_panel() {
    const ROUNDNESS: f32 = 62.6;
    let app = loupe();
    app.set_panel_tab("Effects".into());
    settle(&app);
    let (label, _) = slider_parts(&app, ROUNDNESS_SLIDER);
    assert!(label - GAP >= ROUNDNESS, "whole at the default: {label}");
    right_at(&app, 320.0);
    let (label, _) = slider_parts(&app, ROUNDNESS_SLIDER);
    assert!(label - GAP < ROUNDNESS, "cut at 320");
    right_at(&app, 324.0);
    let (label, _) = slider_parts(&app, ROUNDNESS_SLIDER);
    assert!(label - GAP >= ROUNDNESS, "whole at 324: {label}");
}

/// A width kept from the last run sets the column with the panel,
/// before anything is drawn; a hidden panel leaves it at the least.
#[test]
fn a_kept_width_sets_the_column_at_the_start() {
    let app = loupe();
    let kept = Settings {
        right_width: Some(400.0),
        ..Settings::default()
    };
    show(&app, &kept);
    // The change handlers' one run, as before a frame.
    slint::platform::update_timers_and_animations();
    assert_eq!(app.global::<crate::LabelColumn>().get_width(), MOST);
    app.set_right_hidden(true);
    slint::platform::update_timers_and_animations();
    assert_eq!(app.global::<crate::LabelColumn>().get_width(), LEAST);
    app.set_right_hidden(false);
    slint::platform::update_timers_and_animations();
    assert_eq!(app.global::<crate::LabelColumn>().get_width(), MOST);
}

/// The vignette's Roundness slider's id, on the Effects tab.
const ROUNDNESS_SLIDER: &str = "VignetteSection::roundness-slider";

/// The export sheet keeps its own column, however wide the panel: 68 px
/// or its widest label, which the face on each system sets.
#[test]
fn the_export_sheet_keeps_its_column() {
    let app = loupe();
    app.set_export_open(true);
    let column_at = |width: f32| {
        right_at(&app, width);
        // The row's words, which its choice says to a screen reader.
        let format = ElementHandle::find_by_element_id(&app, "ExportSheet::format-words")
            .next()
            .expect("the Format label")
            .size()
            .width;
        assert_eq!(
            slider_part(
                &app,
                "ExportSheet::quality-slider",
                "EditSlider::label-words"
            )
            .size()
            .width,
            format - GAP
        );
        format
    };
    let column = column_at(334.0);
    assert!(column >= LEAST, "{column}");
    assert_eq!(column_at(420.0), column, "the panel's width leaves it");
}
