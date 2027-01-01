//! The whole of a name the window cuts short, at the pointer after a
//! rest: the strip's and the grid's names, the grid's folder tiles, the
//! grid header's line naming the chosen frame, the open frame's name
//! over the Develop panel, and the folder tree. A name that fits says
//! nothing, and a press takes the name down until the pointer leaves.
//! A strip cell says its file's name whether it is cut or not.
//!
//! And the box every hover text is drawn in: one line for a short one,
//! wrapped for one longer than the box may be wide, whole in the window
//! wherever it comes up.

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::time::Duration;

use std::path::PathBuf;
use std::rc::Rc;

use crate::testing::{settle, state_for, window};
use crate::{App, FolderRow, FolderTile, Shared, Thumb};

const LONG: &str = "a frame named at length off a card reader, 0001.CR3";
const SHORT: &str = "b.CR3";

/// The middles of every Text drawing `words`, top first; its own
/// label is its words, whole.
fn texts(app: &App, words: &str) -> Vec<(f32, f32)> {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    // A frame's name is said by its cell, a folder's by its words.
    let mut found: Vec<_> = ElementHandle::find_by_element_type_name(app, "Text")
        .filter(|e| e.accessible_label().is_some_and(|l| l == words))
        .chain(crate::testing::cell_names(app, words))
        .filter(|e| e.size().width > 0.0)
        .map(|e| {
            let (at, size) = (e.absolute_position(), e.size());
            (at.x + size.width / 2.0, at.y + size.height / 2.0)
        })
        .collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found
}

fn move_to(app: &App, (x, y): (f32, f32)) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
    slint::platform::update_timers_and_animations();
}

fn rest(app: &App, at: (f32, f32)) {
    move_to(app, at);
    mock_elapsed_time(Duration::from_millis(800));
    slint::platform::update_timers_and_animations();
}

fn press_at(app: &App, button: PointerEventButton, (x, y): (f32, f32)) {
    let position = slint::LogicalPosition::new(x, y);
    app.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    app.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    slint::platform::update_timers_and_animations();
}

/// A left press held on `from`, slid onto `to`, and held there past a
/// rest: the hover text then, before the release at `to`.
fn held_onto(app: &App, from: (f32, f32), to: (f32, f32)) -> String {
    move_to(app, from);
    let button = PointerEventButton::Left;
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(from.0, from.1),
        button,
    });
    move_to(app, ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
    move_to(app, to);
    mock_elapsed_time(Duration::from_millis(800));
    slint::platform::update_timers_and_animations();
    let tip = app.get_tip_text().to_string();
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(to.0, to.1),
        button,
    });
    slint::platform::update_timers_and_animations();
    tip
}

fn away(app: &App) {
    move_to(app, (2.0, 2.0));
}

/// The rest, the press and the leaving at `long`, and nothing at
/// `short` when the place has one beside it, with `button` for the
/// press.
fn says_the_whole(
    app: &App,
    long: (f32, f32),
    short: Option<(f32, f32)>,
    name: &str,
    button: PointerEventButton,
) {
    away(app);
    assert_eq!(app.get_tip_text(), "", "nothing before a rest");
    rest(app, long);
    assert_eq!(app.get_tip_text(), name, "the whole name after a rest");
    away(app);
    assert_eq!(app.get_tip_text(), "", "the name leaves with the pointer");
    rest(app, long);
    assert_eq!(app.get_tip_text(), name);
    press_at(app, button, long);
    assert_eq!(app.get_tip_text(), "", "a press takes it down");
    mock_elapsed_time(Duration::from_secs(2));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        app.get_tip_text(),
        "",
        "and it stays down while the pointer does"
    );
    away(app);
    if let Some(short) = short {
        rest(app, short);
        assert_eq!(app.get_tip_text(), "", "a name that fits says nothing");
        away(app);
    }
}

/// A window over frames named `names`, wired as the editor's is, so
/// the strip and the grid lay their cells out.
fn frames(names: &[&str]) -> (App, Rc<Shared>) {
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let files = names
        .iter()
        .map(|n| PathBuf::from("/nowhere").join(n))
        .collect();
    let (state, _worker) = state_for(&app, files);
    crate::cells::set_rows(&app, rows(names));
    settle(&app);
    (app, state)
}

fn rows(names: &[&str]) -> Vec<Thumb> {
    names
        .iter()
        .map(|n| Thumb {
            name: (*n).into(),
            stem: crate::panel::browser::stem_and_kind(std::path::Path::new(n))
                .0
                .into(),
            ..Default::default()
        })
        .collect()
}

#[test]
fn the_strips_names_cut_short_come_up_whole() {
    let (app, _state) = frames(&[LONG, SHORT, "c.CR3"]);
    let long = *texts(&app, LONG)
        .last()
        .expect("the long name in the strip");
    let short = *texts(&app, SHORT)
        .last()
        .expect("the short name in the strip");
    says_the_whole(&app, long, None, LONG, PointerEventButton::Left);
    // The cell says its file's name wherever the pointer rests on it,
    // so a name that fits is said too.
    rest(&app, short);
    assert_eq!(app.get_tip_text(), SHORT, "a name that fits is said");
    away(&app);
    let picture = crate::testing::strip_cell(&app, 0);
    rest(&app, picture);
    assert_eq!(app.get_tip_text(), LONG, "over the picture as well");
    away(&app);
    // A press held on the picture and slid onto the name is no rest
    // on the name.
    assert_eq!(held_onto(&app, picture, long), "", "nothing mid-press");
    away(&app);
    // A re-flow (a thumbnail's shape come in, which the strip shares
    // with the grid) leaves another control's word alone.
    app.set_can_undo(true);
    crate::testing::rest_on_id(&app, "PanelHead::undo-button");
    assert_eq!(app.get_tip_text(), crate::tr!("Undo"));
    assert!(crate::cells::note_aspect(&app, 2, 0.5));
    assert!(crate::cells::take_aspects(&app));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        app.get_tip_text(),
        crate::tr!("Undo"),
        "a re-flow left the word up"
    );
    away(&app);
    crate::testing::rest_on_id(&app, "PanelHead::undo-button");
    assert_eq!(app.get_tip_text(), crate::tr!("Undo"), "and it comes again");
    away(&app);
    let long = *texts(&app, LONG)
        .last()
        .expect("the long name in the strip");
    // A new list makes every cell again, and the one under the pointer
    // never hears it leave: the name goes with the list.
    rest(&app, long);
    assert_eq!(app.get_tip_text(), LONG);
    crate::cells::set_rows(&app, rows(&[LONG, SHORT, "c.CR3", "d.CR3"]));
    for _ in 0..5 {
        mock_elapsed_time(Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
    }
    move_to(&app, (long.0 + 3.0, long.1));
    assert_eq!(app.get_tip_text(), "", "a new list took the name down");
    away(&app);
    // A right press asks for the menu: the name goes, and stays gone.
    rest(&app, long);
    assert_eq!(app.get_tip_text(), LONG);
    press_at(&app, PointerEventButton::Right, long);
    assert_eq!(app.get_tip_text(), "", "the menu's press takes it down");
}

#[test]
fn the_grids_names_and_folders_cut_short_come_up_whole() {
    let mut names = vec![LONG, SHORT];
    let filler: Vec<String> = (0..200).map(|i| format!("f{i:03}.CR3")).collect();
    names.extend(filler.iter().map(String::as_str));
    let (app, _state) = frames(&names);
    let tile = "a folder named at length for the shoot it holds, day one";
    app.set_grid_tiles(ModelRc::new(VecModel::from(vec![
        FolderTile {
            name: tile.into(),
            count: 4,
            offline: false,
        },
        FolderTile {
            name: "day".into(),
            count: 2,
            offline: false,
        },
    ])));
    app.set_grid_open(true);
    settle(&app);
    let long = *texts(&app, LONG)
        .first()
        .expect("the long name in the grid");
    let short = *texts(&app, SHORT)
        .first()
        .expect("the short name in the grid");
    says_the_whole(&app, long, Some(short), LONG, PointerEventButton::Left);
    // The press chose the frame, whose name the grid's header now
    // shows too: the cell's is the one below it, over the strip's.
    let long = *texts(&app, LONG)
        .iter()
        .find(|p| p.1 > 100.0)
        .expect("the long name in the grid");
    // The picture under the name says its own tip, the name whole.
    rest(&app, (long.0, long.1 + 40.0));
    assert_eq!(app.get_tip_text(), LONG, "the picture's own tip");
    // A shape come in moves no cell, the grid's rows being square:
    // the name stays up.
    rest(&app, long);
    assert_eq!(app.get_tip_text(), LONG);
    assert!(crate::cells::note_aspect(&app, 1, 0.5));
    assert!(crate::cells::take_aspects(&app));
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_tip_text(), LONG, "no re-flow, the name still up");
    away(&app);
    let long = *texts(&app, LONG)
        .iter()
        .find(|p| p.1 > 100.0)
        .expect("the long name in the grid");
    rest(&app, (long.0 + 3.0, long.1));
    assert_eq!(app.get_tip_text(), LONG, "back after a move and a rest");
    away(&app);
    // A press held on the picture, as a reorder drag starts, and slid
    // onto the name is no rest on the name.
    assert_eq!(
        held_onto(&app, (long.0, long.1 - 40.0), long),
        "",
        "nothing mid-drag"
    );
    away(&app);
    // The sheet scrolled under a still pointer takes the name down
    // and puts up none for whatever comes under it.
    let long = *texts(&app, LONG)
        .iter()
        .find(|p| p.1 > 100.0)
        .expect("the long name in the grid");
    rest(&app, long);
    assert_eq!(app.get_tip_text(), LONG);
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(long.0, long.1),
        delta_x: 0.0,
        delta_y: -120.0,
    });
    slint::platform::update_timers_and_animations();
    assert!(app.get_grid_scroll() > 0.0, "the sheet scrolled");
    assert_eq!(app.get_tip_text(), "", "a scroll took the name down");
    mock_elapsed_time(Duration::from_secs(2));
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_tip_text(), "", "and put up none");
    // A folder tile's name, the sheet scrolled back first.
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(long.0, long.1),
        delta_x: 0.0,
        delta_y: 1200.0,
    });
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_grid_scroll(), 0.0);
    let tile_at = *texts(&app, tile).first().expect("the tile's name");
    let day = *texts(&app, "day").first().expect("the short tile's name");
    says_the_whole(&app, tile_at, Some(day), tile, PointerEventButton::Left);
}

/// Issue 923: an icon's word came up right under the icon, where the
/// pointer's arrow hangs over it. Wherever on an icon the pointer
/// rests, the word is clear of the arrow: under it, or over the icon at
/// the window's foot, and whole in the window.
#[test]
fn an_icons_word_is_clear_of_the_pointer() {
    icons_words_are_clear_at(100);
}

/// The pointer keeps its size when the UI scale makes the rest smaller
/// or larger.
#[test]
fn an_icons_word_is_clear_of_the_pointer_at_half_scale() {
    icons_words_are_clear_at(50);
}

#[test]
fn an_icons_word_is_clear_of_the_pointer_at_twice_the_scale() {
    icons_words_are_clear_at(200);
}

fn icons_words_are_clear_at(scale: i32) {
    let (app, _state) = frames(&[LONG, SHORT]);
    app.set_ui_scale_started(scale);
    app.set_can_undo(true);
    settle(&app);
    let (mut under, mut over) = (0, 0);
    // Develop, the filmstrip put away, whose bar is then at the
    // window's foot, and Library.
    for layout in ["develop", "no strip", "library"] {
        match layout {
            "no strip" => app.set_strip_hidden(true),
            "library" => app.set_grid_open(true),
            _ => {}
        }
        settle(&app);
        for (at, size) in shown(&app, "TipArea") {
            for (x, y) in low_and_middle(at, size) {
                match word_beside(&app, "App::tip-box", (x, y), at.y, layout) {
                    Some(true) => under += 1,
                    Some(false) => over += 1,
                    None => {}
                }
            }
        }
    }
    assert!(under > 0 && over > 0, "{under} under, {over} over");
}

/// The same for the top bar's icons, whose names come up on a card of
/// their own.
#[test]
fn a_top_bar_icons_name_is_clear_of_the_pointer() {
    top_bar_names_are_clear_at(100);
}

#[test]
fn a_top_bar_icons_name_is_clear_of_the_pointer_at_half_scale() {
    top_bar_names_are_clear_at(50);
}

#[test]
fn a_top_bar_icons_name_is_clear_of_the_pointer_at_twice_the_scale() {
    top_bar_names_are_clear_at(200);
}

fn top_bar_names_are_clear_at(scale: i32) {
    let (app, _state) = frames(&[LONG, SHORT]);
    app.set_ui_scale_started(scale);
    settle(&app);
    let mut seen = 0;
    for (at, size) in shown(&app, "StripIcon") {
        if at.y > 10.0 {
            continue;
        }
        for spot in low_and_middle(at, size) {
            let under = word_beside(&app, "StripCard::card", spot, at.y, "top bar");
            assert_eq!(under, Some(true), "at {spot:?}");
            seen += 1;
        }
    }
    assert!(seen >= 4, "{seen}");
}

type Placed = (slint::LogicalPosition, slint::LogicalSize);

/// The elements of a kind whose middles are in the window.
fn shown(app: &App, kind: &str) -> Vec<Placed> {
    let window = app.window().size().to_logical(app.window().scale_factor());
    ElementHandle::find_by_element_type_name(app, kind)
        .map(|e| (e.absolute_position(), e.size()))
        .filter(|(_, size)| size.width > 0.0 && size.height > 0.0)
        .filter(|(at, size)| {
            (0.0..window.width).contains(&(at.x + size.width / 2.0))
                && (0.0..window.height).contains(&(at.y + size.height / 2.0))
        })
        .collect()
}

fn low_and_middle(at: slint::LogicalPosition, size: slint::LogicalSize) -> [(f32, f32); 2] {
    let x = at.x + size.width / 2.0;
    [(x, at.y + size.height / 2.0), (x, at.y + size.height - 2.0)]
}

/// The pointer rested on `spot` of an icon whose top is at `top`:
/// whether the word that came up in the box `id` is under the pointer's
/// arrow, or else over the icon; none if no word came up.
fn word_beside(app: &App, id: &str, spot: (f32, f32), top: f32, layout: &str) -> Option<bool> {
    // A card fades out and in; `settle` would take the pointer away.
    let faded = || {
        mock_elapsed_time(Duration::from_millis(300));
        slint::platform::update_timers_and_animations();
    };
    away(app);
    faded();
    rest(app, spot);
    faded();
    let tip = ElementHandle::find_by_element_id(app, id).next()?;
    let (at, size) = (tip.absolute_position(), tip.size());
    let window = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        at.y >= 0.0 && at.y + size.height <= window.height,
        "{layout}: the word at {at:?} leaves the window"
    );
    // An arrow some 20 px tall at 100 %, its tip at the pointer.
    let arrow = 20.0 * 100.0 / app.get_ui_scale_started() as f32;
    let under = at.y >= spot.1 + arrow;
    assert!(
        under || at.y + size.height <= top,
        "{layout}: the word at {at:?}, {size:?} is in the way at {spot:?}"
    );
    Some(under)
}

/// The grid scrolled, and holding its rows in place as pictures bring
/// their shapes in, moves no other control: the word over a header
/// button stays up.
#[test]
fn the_grid_holding_its_place_leaves_a_buttons_word_up() {
    let names: Vec<String> = (0..300).map(|i| format!("f{i:03}.CR3")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (app, _state) = frames(&names);
    app.set_sort_menu(crate::SortMenu {
        tip: "Sort: Capture time".into(),
        ..Default::default()
    });
    app.set_grid_open(true);
    settle(&app);
    let cell = *texts(&app, "f005.CR3").first().expect("a cell's name");
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(cell.0, cell.1),
        delta_x: 0.0,
        delta_y: -600.0,
    });
    slint::platform::update_timers_and_animations();
    let scroll = app.get_grid_scroll();
    assert!(scroll > 0.0, "the sheet scrolled");
    crate::testing::rest_on_id(&app, "SortButton::root");
    assert_eq!(app.get_tip_text(), "Sort: Capture time");
    // Every picture above the view comes in wide: the rows above get
    // shorter, and the sheet's scroll moves to hold what is on screen.
    for row in 0..60 {
        crate::cells::note_aspect(&app, row, 3.0);
    }
    crate::panel::browser::reshape(&app);
    slint::platform::update_timers_and_animations();
    assert_ne!(app.get_grid_scroll(), scroll, "the sheet held its place");
    assert_eq!(
        app.get_tip_text(),
        "Sort: Capture time",
        "the word stayed up"
    );
}

#[test]
fn the_open_frames_name_cut_short_comes_up_whole() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let long = "a frame named at such length that the panel's head cuts it short, 0001.CR3";
    app.set_file_name(long.into());
    let at = *texts(&app, long).first().expect("the head's name");
    // A name that fits, in the same place.
    app.set_file_name(SHORT.into());
    let short = *texts(&app, SHORT).first().expect("the short name");
    app.set_file_name(long.into());
    away(&app);
    rest(&app, short);
    assert_eq!(app.get_tip_text(), long);
    away(&app);
    app.set_file_name(SHORT.into());
    rest(&app, short);
    assert_eq!(app.get_tip_text(), "", "a name that fits says nothing");
    app.set_file_name(long.into());
    says_the_whole(&app, at, None, long, PointerEventButton::Left);
}

#[test]
fn the_folder_trees_names_cut_short_come_up_whole() {
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let long = "a folder named at length for the shoot it holds, day two";
    let row = |name: &str, depth: i32| FolderRow {
        name: name.into(),
        path: format!("/nowhere/{name}").into(),
        depth,
        count: 3,
        children: false,
        expanded: false,
        open: false,
    };
    app.set_folder_tree(ModelRc::new(VecModel::from(vec![
        row("shoots", 0),
        row(long, 1),
    ])));
    // FOLDERS is Library's.
    app.set_grid_open(true);
    app.set_folder_tree_shown(true);
    settle(&app);
    let at = *texts(&app, long).first().expect("the long folder's row");
    let short = *texts(&app, "shoots")
        .first()
        .expect("the short folder's row");
    says_the_whole(&app, at, Some(short), long, PointerEventButton::Left);
}

/// The two shipped presets whose names differ in their last word: at
/// the left pane's own width, where the row may cut that word off, each
/// one's whole name comes up at the pointer. One that fits says nothing.
#[test]
fn a_presets_name_cut_short_comes_up_whole() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1200.0));
    let (state, _worker) = state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let dir = crate::testing::scratch_dir("preset-name-tips");
    let store = greycard_edit::preset::Store::at(dir.join("presets"));
    let long = [
        // Long enough to be cut short in any system's font.
        "Blue and Yellow Polarizer for Skies and Water, Blue",
        "Blue and Yellow Polarizer for Skies and Water, Gold",
    ];
    let edit = greycard_edit::Edit::default();
    for name in long.into_iter().chain(["Fog"]) {
        let light = [greycard_edit::Section::Light];
        let preset = greycard_edit::Preset::from_edit(name, &edit, &light);
        store.save(&preset).unwrap();
    }
    {
        let mut st = state.borrow_mut();
        st.develop.preset_store = Some(store);
        crate::panel::assets::refresh_presets(&mut st, &app);
    }
    settle(&app);
    // The row says its name; the middle of it is over the name.
    let at = |name: &str| {
        let row = ElementHandle::find_by_accessible_label(&app, name)
            .find(|e| e.size().width > 0.0)
            .expect("the preset's row");
        let (at, size) = (row.absolute_position(), row.size());
        (at.x + size.width / 3.0, at.y + size.height / 2.0)
    };
    for name in long {
        says_the_whole(
            &app,
            at(name),
            Some(at("Fog")),
            name,
            PointerEventButton::Right,
        );
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });
        settle(&app);
    }
}

/// A slider's label the panel cuts short, as French cuts Highlights at
/// the default width, comes up whole
/// after a rest on the label; a label that fits says nothing, and nor
/// does the slider's track.
#[test]
fn a_cut_label_in_the_panel_comes_up_whole() {
    let app = window(1);
    let _fr = crate::testing::in_language("fr");
    let label_of = |id: &str| {
        let (at, size) = crate::testing::by_id(&app, id);
        let label = ElementHandle::find_by_element_id(&app, id)
            .next()
            .and_then(|e| e.accessible_label())
            .expect("the control names itself")
            .to_string();
        (
            label,
            (at.x + 6.0, at.y + size.height / 2.0),
            at.x + size.width,
        )
    };
    app.set_panel_tab("Develop".into());
    settle(&app);
    let (whole, at, end) = label_of("LightSection::highlights-slider");
    assert_eq!(whole, "Hautes lumières", "the slider's label, in French");
    says_the_whole(&app, at, None, &whole, PointerEventButton::Left);
    rest(&app, (end - 90.0, at.1));
    assert_eq!(app.get_tip_text(), "", "the track says nothing");
    away(&app);
    let (_, fits, _) = label_of("LightSection::shadows-slider");
    rest(&app, fits);
    assert_eq!(app.get_tip_text(), "", "a label that fits says nothing");
    away(&app);
}

/// The box a hover text is drawn in and its words' own size, `None`
/// with none up.
fn tip_box(app: &App) -> Option<(Placed, slint::LogicalSize)> {
    let bounds = |id: &str| {
        ElementHandle::find_by_element_id(app, id)
            .next()
            .map(|e| (e.absolute_position(), e.size()))
    };
    Some((bounds("App::tip-box")?, bounds("App::tip-label")?.1))
}

/// The box is whole in the window, and no wider than it may be.
fn holds(app: &App, (at, size): Placed, what: &str) {
    let window = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        size.width <= TIP_MOST,
        "{what}: {size:?} is wider than a hover text may be"
    );
    assert!(
        at.x >= 0.0
            && at.y >= 0.0
            && at.x + size.width <= window.width
            && at.y + size.height <= window.height,
        "{what}: {size:?} at {at:?} leaves the window, {window:?}"
    );
}

/// The `most` of `App::tip-box`, in app.slint.
const TIP_MOST: f32 = 420.0;

/// The narrowest the window goes, near enough.
const NARROW: f32 = 670.0;

/// Library with its sort button, whose words a test may set.
fn sort_button() -> (App, Rc<Shared>) {
    let (app, state) = frames(&[SHORT]);
    app.set_grid_open(true);
    settle(&app);
    (app, state)
}

/// The hover text of the sort button, saying `words`.
fn sort_says(app: &App, words: &str) -> (Placed, slint::LogicalSize) {
    away(app);
    app.set_sort_menu(crate::SortMenu {
        tip: words.into(),
        ..Default::default()
    });
    settle(app);
    crate::testing::rest_on_id(app, "SortButton::root");
    assert_eq!(app.get_tip_text(), words);
    tip_box(app).expect("the hover text")
}

/// The hover text of the open frame's name over the Develop panel, a
/// name the panel cuts short, in a window `width` wide: the box's
/// place and its words' size.
fn name_says(width: f32, name: &str) -> (App, Placed, slint::LogicalSize) {
    let app = window(1);
    app.window().set_size(slint::LogicalSize::new(width, 700.0));
    app.set_file_name(name.into());
    settle(&app);
    let at = *texts(&app, name).first().expect("the head's name");
    rest(&app, at);
    assert_eq!(app.get_tip_text(), name);
    let (placed, label) = tip_box(&app).expect("the hover text");
    (app, placed, label)
}

/// `words` made 1.3 times as long, as a translation may be, by saying
/// their beginning again.
fn longer(words: &str) -> String {
    let more: String = words.chars().take(words.chars().count() * 3 / 10).collect();
    format!("{words} {more}")
}

/// A short hover text is one line, its box fitted to it, under the
/// control and starting where it does, at any scale of the screen: a
/// box a hair narrower than its words would break them in two.
#[test]
fn a_short_hover_text_is_one_line() {
    let (app, _state) = sort_button();
    for scale in [1.0, 1.05, 1.25, 1.5, 1.75, 2.0] {
        app.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        app.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(1500.0, 950.0),
        });
        let line = sort_says(&app, "Undo").1.height;
        for words in [
            "Sort: Capture time",
            "Fills what the picture does not cover",
        ] {
            let ((at, size), label) = sort_says(&app, words);
            let button = crate::testing::by_id(&app, "SortButton::root");
            let what = format!("{words:?} at {scale}");
            assert_eq!(label.height, line, "{what}: one line");
            assert_eq!(size.width, label.width + 16.0, "{what}");
            assert_eq!(size.height, line + 8.0, "{what}");
            assert!((at.x - button.0.x).abs() < 0.01, "{what}: {at:?}");
            assert!(at.y > button.0.y + button.1.height, "{what}: {at:?}");
        }
    }
}

/// A hover text longer than its box may be wide wraps and stays in the
/// window: words, lines of its own, and a name with nowhere to break.
#[test]
fn a_long_hover_text_wraps() {
    let words = "every word of it said, however narrow the window is, ".repeat(4);
    let words = words.trim();
    let name = "a_folder_named_at_length_".repeat(8);
    let (app, _state) = sort_button();
    let line = sort_says(&app, "Undo").1.height;
    let lines = format!("x0.tif\n{words}\nISO 100");
    for (words, least) in [(words, 2.0), (&name, 2.0), (&lines, 4.0)] {
        let (placed, label) = sort_says(&app, words);
        holds(&app, placed, words);
        assert!(label.height >= least * line, "{label:?} of {line} a line");
        assert_eq!(placed.1.height, label.height + 8.0);
    }
    for words in [words, &name] {
        let (app, placed, label) = name_says(NARROW, words);
        holds(&app, placed, words);
        assert!(label.height >= 2.0 * line, "{label:?} of {line} a line");
    }
}

/// With room under its control for one line and not for two, a hover
/// text of two goes over it, clear of the pointer, as one line does
/// with no room for one.
#[test]
fn a_wrapped_hover_text_goes_over_its_control() {
    let (app, _state) = sort_button();
    let words = "every word of it said, however narrow the window is, and on";
    let two = format!("{words} {words}");
    let ((under, one), _) = sort_says(&app, words);
    let ((_, tall), _) = sort_says(&app, &two);
    assert!(tall.height > one.height);
    // Lower than the app lets its window be, to bring the foot up to
    // the one control whose words we can set.
    let foot = (under.y + (one.height + tall.height) / 2.0 + 4.0).round();
    app.window().set_size(slint::LogicalSize::new(1500.0, foot));
    let ((at, size), _) = sort_says(&app, words);
    let button = crate::testing::by_id(&app, "SortButton::root");
    holds(&app, (at, size), words);
    assert!(at.y > button.0.y + button.1.height, "one line under it");
    let ((at, size), _) = sort_says(&app, &two);
    holds(&app, (at, size), &two);
    assert_eq!(size.height, tall.height);
    assert!(at.y + size.height <= button.0.y, "two over it: {at:?}");
}

/// The longest hover text in the app, the Past the edge switch's, at
/// the narrowest window, in English and at the length of a translation.
/// With `GREYCARD_TIP_CAPTURE_DIR` set, pictures of it go there.
#[test]
fn the_longest_hover_text_fits_the_narrowest_window() {
    crate::testing::drawing_backend();
    let capture = |app: &App, name: &str| {
        if let Some(dir) = std::env::var_os("GREYCARD_TIP_CAPTURE_DIR") {
            let s = app.window().take_snapshot().expect("a drawing backend");
            image::RgbaImage::from_raw(s.width(), s.height(), s.as_bytes().to_vec())
                .expect("a whole frame")
                .save(PathBuf::from(dir).join(format!("{name}.png")))
                .expect("saving the capture");
        }
    };
    let mut placed = Vec::new();
    let mut words = String::new();
    for width in [NARROW, 1500.0] {
        let app = window(1);
        app.window().set_size(slint::LogicalSize::new(width, 700.0));
        let (_state, _worker) = crate::testing::retouch_state(&app);
        app.set_panel_tab("Crop".into());
        settle(&app);
        let label = crate::testing::toggle_by_id(&app, "CropSection::past-edge-toggle").label;
        rest(&app, (label.0.x + 20.0, label.0.y + label.1.height / 2.0));
        words = app.get_tip_text().to_string();
        assert!(words.len() > 100, "{words:?}");
        placed.push((app.clone_strong(), tip_box(&app).expect("the hover text").0));
        capture(&app, &format!("past-the-edge-{width}"));
    }
    for (app, placed) in placed {
        holds(&app, placed, "Past the edge");
    }
    for width in [NARROW, 1500.0] {
        for words in [words.clone(), longer(&words)] {
            let (app, placed, _) = name_says(width, &words);
            capture(&app, &format!("{}-letters-{width}", words.len()));
            holds(&app, placed, &words);
        }
    }
}
