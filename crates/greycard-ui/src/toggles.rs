//! The `Toggle`'s layout: the switch beside its label, or at the
//! row's right edge where a use asks, or where the sliders' label
//! column ends; a label too long for the row cut so the switch stays
//! in it, or on a column wrapped; and a click flipping it only on the
//! label, the gap, and the switch. Tried on a bench of our own, one
//! switch whose row we size and label as no panel does, and on the
//! editor's own rows.

use slint::ComponentHandle;
use slint::{LogicalPosition, LogicalSize};

use crate::testing::{Bounds, ToggleParts, click, press};

// No edition, as the editor's own build sets none: the bench compiles
// `controls.slint` under the same language behavior as the editor.
#[allow(deprecated)]
mod bench_ui {
    slint::slint! {
        import { Toggle, Tips } from "../../greycard-slint/ui/controls.slint";
        export component Bench inherits Window {
            width: 400px;
            height: 60px;
            in property <string> label;
            in property <length> row-width: 300px;
            in property <bool> at-end;
            in property <length> column;
            in property <length> end-room;
            out property <length> room-x: t.room-x;
            out property <bool> lit: t.lit;
            in-out property <bool> on;
            in property <bool> enabled: true;
            in property <string> tip;
            // The hover text up, from the controls' own global.
            out property <string> tip-up: Tips.text;
            out property <length> label-x: t.label-x;
            out property <length> label-width: t.label-width;
            out property <length> switch-x: t.switch-x;
            out property <length> target-x: t.target-x;
            out property <length> target-width: t.target-width;
            out property <length> row-height: t.height;
            // What holds the keys behind the row, as the window's own scope
            // does: focused at the start, and whether it still is.
            out property <bool> behind-focused: behind.has-focus;
            forward-focus: behind;
            behind := FocusScope { }
            t := Toggle {
                x: 20px;
                y: 10px;
                width: root.row-width;
                label: root.label;
                switch-at-end: root.at-end;
                column: root.column;
                end-room: root.end-room;
                enabled: root.enabled;
                tip: root.tip;
                checked <=> root.on;
            }
        }
    }
}
use bench_ui::Bench;

/// The switch's width, the gap after a label (`Theme.space-2`), and
/// the row's place and height on the bench.
const SWITCH: f32 = 34.0;
const GAP: f32 = 8.0;
const ROW_X: f32 = 20.0;
const ROW_Y: f32 = 10.0;
const ROW_H: f32 = 28.0;

const LONG: &str = "Traiter un JPEG à côté de son raw comme une image distincte";

fn bench(label: &str, at_end: bool) -> Bench {
    crate::testing::backend();
    let b = Bench::new().expect("the bench builds");
    b.set_label(label.into());
    b.set_at_end(at_end);
    b.show().expect("the bench shows");
    b
}

fn bounds(x: f32, width: f32) -> Bounds {
    (
        LogicalPosition::new(ROW_X + x, ROW_Y),
        LogicalSize::new(width, ROW_H),
    )
}

fn parts(b: &Bench) -> ToggleParts {
    ToggleParts {
        row: bounds(0.0, b.get_row_width()),
        label: bounds(b.get_label_x(), b.get_label_width()),
        switch: bounds(b.get_switch_x(), SWITCH),
        target: bounds(b.get_target_x(), b.get_target_width()),
    }
}

fn left(b: Bounds) -> f32 {
    b.0.x
}

fn right(b: Bounds) -> f32 {
    b.0.x + b.1.width
}

fn middle_y(b: Bounds) -> f32 {
    b.0.y + b.1.height / 2.0
}

fn click_at(b: &Bench, x: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = LogicalPosition::new(x, ROW_Y + ROW_H / 2.0);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        b.window().dispatch_event(event);
    }
}

/// The switch sits a gap after its label at the row's left, not at
/// its right edge.
#[test]
fn the_switch_sits_beside_its_label() {
    let b = bench("As shot", false);
    let p = parts(&b);
    assert_eq!(left(p.label), left(p.row));
    assert!(p.label.1.width > 20.0, "the label has its width: {p:?}");
    assert_eq!(left(p.switch), right(p.label) + GAP, "{p:?}");
    assert!(right(p.switch) < right(p.row) - 100.0, "{p:?}");
}

/// With no label the switch is where it always was, at the row's
/// right edge with no gap before it, whichever placement is asked
/// for, and the target is the switch alone.
#[test]
fn an_unlabeled_switch_keeps_the_right_edge() {
    for at_end in [false, true] {
        let b = bench("", at_end);
        let p = parts(&b);
        assert_eq!(right(p.switch), right(p.row), "{p:?}");
        assert_eq!(p.label.1.width, 0.0);
        assert_eq!(
            (left(p.target), right(p.target)),
            (left(p.switch), right(p.switch))
        );
        assert!(b.get_behind_focused(), "the keys start behind the row");
        click_at(&b, left(p.row) + 10.0);
        assert!(!b.get_on(), "the row's empty left is not the switch");
        assert!(b.get_behind_focused(), "nor does it take the keys");
        click_at(&b, left(p.switch) + 4.0);
        assert!(b.get_on());
    }
}

/// A label longer than the row is cut short of the switch and the
/// switch stays inside the row, at any row width down to the switch's
/// own, beside its label or at the edge.
#[test]
fn a_long_label_never_pushes_the_switch_out() {
    for (at_end, column) in [(false, 0.0), (true, 0.0), (false, 400.0)] {
        let b = bench(LONG, at_end);
        b.set_column(column);
        for row in [300.0, 160.0, 60.0, 42.0, SWITCH] {
            b.set_row_width(row);
            let p = parts(&b);
            let says = format!("at the end {at_end}, a column of {column}, a row of {row}: {p:?}");
            assert!(left(p.label) >= left(p.row), "{says}");
            if p.label.1.width > 0.0 {
                assert!(right(p.label) + GAP <= left(p.switch) + 0.01, "{says}");
            }
            assert!(left(p.switch) >= left(p.row), "{says}");
            // A row narrower than the switch cannot hold it; it starts
            // at the row's left all the same.
            if row >= SWITCH {
                assert!(right(p.switch) <= right(p.row) + 0.01, "{says}");
                // Cut, the label fills what the switch leaves.
                assert_eq!(right(p.switch), right(p.row), "{says}");
            }
            assert!(right(p.target) <= right(p.switch) + 0.01, "{says}");
        }
        // Only as wide as the switch: the switch fills the row, the
        // label has no room.
        b.set_row_width(SWITCH);
        let p = parts(&b);
        assert_eq!(
            (left(p.switch), right(p.switch)),
            (left(p.row), right(p.row))
        );
        assert_eq!(p.label.1.width, 0.0);
    }
}

/// On a column the switch starts where the column ends, whatever its
/// label's length, and the label keeps the row's left: a column of
/// switches lines up, as the sliders' tracks do. The target runs from
/// the label to the switch, the run between them in it; the row past
/// the switch flips nothing.
#[test]
fn on_a_column_the_switch_starts_where_the_column_ends() {
    const COLUMN: f32 = 82.0;
    let b = bench("Radius", false);
    b.set_column(COLUMN);
    for label in ["Radius", "Auto radius", LONG] {
        b.set_label(label.into());
        let p = parts(&b);
        assert_eq!(left(p.label), left(p.row), "{label}: {p:?}");
        assert_eq!(left(p.switch), left(p.row) + COLUMN, "{label}: {p:?}");
        assert!(
            right(p.label) + GAP <= left(p.switch) + 0.01,
            "{label}: {p:?}"
        );
        assert_eq!(
            (left(p.target), right(p.target)),
            (left(p.label), right(p.switch)),
            "{label}"
        );
    }
    b.set_label("Radius".into());
    let p = parts(&b);
    assert!(right(p.label) + GAP < left(p.switch) - 10.0, "{p:?}");
    click_at(&b, right(p.switch) + 10.0);
    assert!(!b.get_on(), "the row past the switch");
    assert!(b.get_behind_focused(), "nor does it take the keys");
    click_at(&b, left(p.switch) - 6.0);
    assert!(b.get_on(), "the run between the label and the switch");
    click_at(&b, left(p.switch) + SWITCH / 2.0);
    assert!(!b.get_on(), "the switch");
}

/// A label longer than its column wraps in it, a gap short of the
/// switch, rather than lose its words: the row grows by its lines and
/// the switch stays where the column ends. Off a column the same label
/// keeps one line, cut, as before; the edge placement and a switch
/// with no label take no column.
#[test]
fn on_a_column_a_long_label_wraps_before_the_switch() {
    const COLUMN: f32 = 82.0;
    let b = bench("Chromatic aberration", false);
    let one_line = b.get_row_height();
    assert_eq!(one_line, ROW_H);
    b.set_column(COLUMN);
    let p = parts(&b);
    assert_eq!(left(p.switch), left(p.row) + COLUMN, "{p:?}");
    assert_eq!(right(p.label) + GAP, left(p.switch), "{p:?}");
    // Two lines of a small face (GitHub's Ubuntu runner's) are no
    // taller than the row, so the row need not grow for them; the
    // longer label below takes more lines than any face fits in it.
    let two_lines = b.get_row_height();
    assert!(two_lines >= one_line, "wrapped: {two_lines}");
    b.set_label(LONG.into());
    let p = parts(&b);
    assert_eq!(left(p.switch), left(p.row) + COLUMN, "{p:?}");
    assert_eq!(p.label.1.width, COLUMN - GAP, "{p:?}");
    assert!(b.get_row_height() > two_lines, "more lines");
    b.set_column(0.0);
    assert_eq!(b.get_row_height(), one_line, "off the column, one line");
    b.set_column(COLUMN);

    b.set_at_end(true);
    assert_eq!(b.get_row_height(), one_line, "at the end, one line");
    let p = parts(&b);
    assert_eq!(right(p.switch), right(p.row), "at the end: {p:?}");
    b.set_at_end(false);
    b.set_label("".into());
    let p = parts(&b);
    assert_eq!(right(p.switch), right(p.row), "no label: {p:?}");
}

/// At the edge, the switch keeps the row's right and the label sits a
/// gap left of it; the target runs from the label to the switch.
#[test]
fn at_the_end_the_label_sits_against_the_switch() {
    let b = bench("As shot", true);
    let p = parts(&b);
    assert_eq!(right(p.switch), right(p.row), "{p:?}");
    assert_eq!(right(p.label) + GAP, left(p.switch), "{p:?}");
    assert!(left(p.label) > left(p.row) + 100.0, "{p:?}");
    assert_eq!(
        (left(p.target), right(p.target)),
        (left(p.label), right(p.switch))
    );
    assert!(b.get_behind_focused(), "the keys start behind the row");
    click_at(&b, left(p.row) + 10.0);
    assert!(!b.get_on(), "the empty run left of the label");
    assert!(b.get_behind_focused(), "nor does it take the keys");
    click_at(&b, left(p.label) + 4.0);
    assert!(b.get_on(), "the label flips it");
}

/// At the edge with room kept for the owner's controls, the label
/// goes to the row's left and the switch keeps its right; the room
/// between is clear, a click there neither flipping it nor taking the
/// keys, while the label and the switch each still flip it. A label
/// too long for what is left is cut short of the room.
#[test]
fn room_kept_before_the_switch_is_the_owners() {
    const ROOM: f32 = 150.0;
    let b = bench("As shot", true);
    b.set_end_room(ROOM);
    let p = parts(&b);
    assert_eq!(left(p.label), left(p.row), "{p:?}");
    assert_eq!(right(p.switch), right(p.row), "{p:?}");
    let room = ROW_X + b.get_room_x();
    assert_eq!(room + ROOM + GAP, left(p.switch), "{p:?}");
    assert!(right(p.label) + GAP <= room, "{p:?}");
    assert_eq!(
        (left(p.target), right(p.target)),
        (left(p.label), right(p.label) + GAP)
    );
    // The switch lights under the pointer on its own target, as it
    // does over the label; not over the room. Before any click, which
    // would give it the keys and light it whatever the pointer does.
    let hover = |x: f32| {
        b.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: LogicalPosition::new(x, ROW_Y + ROW_H / 2.0),
            });
        b.get_lit()
    };
    assert!(!hover(room + ROOM / 2.0), "the room lights nothing");
    assert!(hover(left(p.switch) + SWITCH / 2.0), "the switch lights");
    assert!(!hover(room + ROOM / 2.0), "and goes out past it");
    assert!(hover(left(p.label) + 4.0), "the label lights it");
    for x in [room + 4.0, room + ROOM / 2.0, left(p.switch) - 4.0] {
        click_at(&b, x);
        assert!(!b.get_on(), "the room at {x}");
        assert!(b.get_behind_focused(), "nor does it take the keys");
    }
    click_at(&b, left(p.label) + 4.0);
    assert!(b.get_on(), "the label flips it");
    click_at(&b, left(p.switch) + SWITCH / 2.0);
    assert!(!b.get_on(), "the switch flips it");

    b.set_label(LONG.into());
    let p = parts(&b);
    assert_eq!(left(p.label), left(p.row), "{p:?}");
    assert_eq!(right(p.label) + GAP, room, "cut at the room: {p:?}");
}

/// A click on the label, the gap, or the switch flips it; one in the
/// row's empty run past the switch does not.
#[test]
fn only_the_label_the_gap_and_the_switch_flip_it() {
    let b = bench("As shot", false);
    let p = parts(&b);
    assert_eq!(
        (left(p.target), right(p.target)),
        (left(p.label), right(p.switch))
    );
    click_at(&b, right(p.switch) + 10.0);
    click_at(&b, right(p.row) - 12.0);
    assert!(!b.get_on(), "the empty run is not the switch");
    assert!(b.get_behind_focused(), "nor does it take the keys");
    click_at(&b, left(p.label) + 4.0);
    assert!(b.get_on(), "the label flips it");
    click_at(&b, right(p.label) + GAP / 2.0);
    assert!(!b.get_on(), "the gap flips it");
    click_at(&b, left(p.switch) + SWITCH / 2.0);
    assert!(b.get_on(), "the switch flips it");
}

/// In the editor: As shot keeps its switch at the White balance row's
/// right edge, the words at the row's left, and Auto and Neutral in
/// between, clear of the switch by twice its gap; a click between
/// Neutral and the switch flips nothing, and a click on the switch
/// flips it; the
/// left pane's With subfolders has its switch beside the words, and a
/// click at the row's right edge leaves it be. A click on either row's
/// empty run does not take the keys either: Space after it does not
/// flip the switch.
#[test]
fn the_editors_switches_sit_where_their_rows_ask() {
    let app = crate::testing::window(1);
    app.set_panel_tab("Develop".into());
    app.set_collapsed_wb(false);
    let shot = crate::testing::toggle_by_id(&app, "WhiteBalanceSection::as-shot-toggle");
    assert_eq!(right(shot.switch), right(shot.row), "{shot:?}");
    assert_eq!(left(shot.label), left(shot.row), "{shot:?}");
    let auto = crate::testing::by_id(&app, "WhiteBalanceSection::auto-button");
    let neutral = crate::testing::by_id(&app, "WhiteBalanceSection::neutral-button");
    let shot = crate::testing::toggle_by_id(&app, "WhiteBalanceSection::as-shot-toggle");
    for b in [auto, neutral] {
        assert!(
            b.0.y >= shot.row.0.y && b.0.y + b.1.height <= shot.row.0.y + shot.row.1.height,
            "in the row: {b:?} {shot:?}"
        );
    }
    assert!(right(shot.label) + GAP <= left(auto), "{shot:?} {auto:?}");
    assert!(right(auto) <= left(neutral), "{auto:?} {neutral:?}");
    assert!(
        right(neutral) + 2.0 * GAP <= left(shot.switch),
        "{neutral:?} {shot:?}"
    );
    let was = app.get_as_shot();
    click(&app, right(neutral) + GAP, middle_y(shot.row));
    assert_eq!(app.get_as_shot(), was, "between Neutral and the switch");
    press(&app, " ");
    assert_eq!(app.get_as_shot(), was, "Space after it");
    // A click on Auto or on Neutral is theirs, never the switch's: each
    // calls its own callback, counted here in place of the window's,
    // and As shot stays as it was.
    let autos = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = autos.clone();
    app.on_wb_auto(move || counted.set(counted.get() + 1));
    let picks = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = picks.clone();
    app.on_pick_started(move |_| counted.set(counted.get() + 1));
    click(&app, left(auto) + 12.0, middle_y(auto));
    assert_eq!((autos.get(), app.get_as_shot()), (1, was), "Auto");
    click(
        &app,
        left(neutral) + neutral.1.width / 2.0,
        middle_y(neutral),
    );
    assert_eq!((picks.get(), app.get_as_shot()), (1, was), "Neutral");

    // FOLDERS is Library's.
    app.set_folder_tree_shown(true);
    app.set_grid_open(true);
    crate::testing::settle(&app);
    let sub = crate::testing::toggle_by_id(&app, "FoldersSection::subfolders-toggle");
    assert_eq!(left(sub.switch), right(sub.label) + GAP, "{sub:?}");
    assert!(right(sub.switch) < right(sub.row) - 40.0, "{sub:?}");
    let was_sub = app.get_folder_tree_subfolders();
    click(&app, right(sub.row) - 6.0, middle_y(sub.row));
    assert_eq!(
        app.get_folder_tree_subfolders(),
        was_sub,
        "the row's empty right"
    );
    press(&app, " ");
    assert_eq!(
        app.get_folder_tree_subfolders(),
        was_sub,
        "Space after the row's empty right"
    );

    app.set_grid_open(false);
    crate::testing::settle(&app);
    crate::testing::click_switch_by_id(&app, "WhiteBalanceSection::as-shot-toggle");
    assert_eq!(app.get_as_shot(), !was);
    app.set_grid_open(true);
    crate::testing::settle(&app);
    let sub = crate::testing::toggle_by_id(&app, "FoldersSection::subfolders-toggle");
    let was = was_sub;
    click(&app, left(sub.label) + 4.0, middle_y(sub.row));
    assert_eq!(app.get_folder_tree_subfolders(), !was, "the words");
}

/// In the editor: As shot's row keeps the whole of its label. At the
/// default panel the dropper has its word; at the panel's least width
/// it is the pipette alone, square, and still named Neutral, and the
/// label is as wide as at the default: not cut.
#[test]
fn the_as_shot_row_keeps_its_label_at_the_least_width() {
    let app = crate::testing::window(1);
    app.set_panel_tab("Develop".into());
    app.set_collapsed_wb(false);
    let id = "WhiteBalanceSection::neutral-button";
    let mut labels = Vec::new();
    for least in [false, true] {
        if least {
            app.set_right_size(280.0);
            crate::testing::settle(&app);
            crate::testing::settle(&app);
        }
        let (_, size) = crate::testing::by_id(&app, id);
        assert_eq!(size.width == size.height, least, "{size:?}");
        assert_eq!(crate::testing::label_of(&app, id), "Neutral");
        let shot = crate::testing::toggle_by_id(&app, "WhiteBalanceSection::as-shot-toggle");
        assert_eq!(left(shot.label), left(shot.row), "{shot:?}");
        labels.push(shot.label.1.width);
    }
    assert!(labels[0] > 0.0, "{labels:?}");
    assert_eq!(labels[0], labels[1], "the label whole at the least width");
}

/// In the editor: the switches of the sections that have sliders too,
/// Light, Noise, Sharpen, and Lens, start where those sliders' tracks
/// do, at the panel's label column, at the default panel and at a wide
/// one.
#[test]
fn the_develop_switches_start_at_the_tracks() {
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    app.set_panel_tab("Develop".into());
    app.set_highlight_fill_shown(true);
    app.set_collapsed_light(false);
    app.set_collapsed_noise(false);
    app.set_collapsed_sharpen(false);
    app.set_collapsed_lens(false);
    let mut columns = Vec::new();
    for wide in [false, true] {
        if wide {
            app.set_right_size(460.0);
            crate::testing::settle(&app);
            crate::testing::settle(&app);
        }
        let column = app.global::<crate::LabelColumn>().get_width();
        columns.push(column);
        for id in [
            "LightSection::highlight-fill-switch",
            "SharpenSection::auto-radius-toggle",
            "SharpenSection::auto-threshold-toggle",
            "SharpenSection::show-mask-toggle",
            "LensSection::profile-toggle",
            "LensSection::scale-toggle",
        ] {
            let t = crate::testing::toggle_by_id(&app, id);
            assert_eq!(left(t.label), left(t.row), "{id}, wide {wide}: {t:?}");
            assert_eq!(
                left(t.switch),
                left(t.row) + column,
                "{id}, wide {wide}: {t:?}"
            );
        }
    }
    assert!(columns[1] > columns[0], "the column widened: {columns:?}");
}

/// The pointer moved onto `x` on the row and left to rest there.
fn rest_at(b: &Bench, x: f32) {
    use slint::platform::WindowEvent;
    let position = LogicalPosition::new(x, ROW_Y + ROW_H / 2.0);
    b.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    slint::platform::update_timers_and_animations();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
    slint::platform::update_timers_and_animations();
}

/// A greyed switch with a tip says it at the pointer after a rest, on
/// the label and on the switch, and a click there still flips nothing
/// and takes no keys; one with no tip says nothing; and a tip goes
/// when the pointer leaves.
#[test]
fn a_greyed_switch_says_its_tip_and_still_flips_nothing() {
    const WHY: &str = "Not in the lens profile";
    let b = bench("Vignetting", false);
    b.set_enabled(false);
    let p = parts(&b);
    rest_at(&b, left(p.label) + 4.0);
    assert_eq!(b.get_tip_up(), "", "no tip, nothing said");
    rest_at(&b, right(p.row) - 4.0);

    b.set_tip(WHY.into());
    rest_at(&b, left(p.switch) + 4.0);
    assert_eq!(b.get_tip_up(), WHY);
    rest_at(&b, right(p.row) - 4.0);
    assert_eq!(b.get_tip_up(), "", "gone on leaving");
    rest_at(&b, left(p.label) + 4.0);
    assert_eq!(b.get_tip_up(), WHY);
    click_at(&b, left(p.label) + 4.0);
    click_at(&b, left(p.switch) + 4.0);
    assert!(!b.get_on(), "greyed, it flips nothing");
    assert!(b.get_behind_focused(), "nor takes the keys");

    // Back in hand, the tip taken away: a click flips it again.
    b.set_tip("".into());
    b.set_enabled(true);
    click_at(&b, left(p.switch) + 4.0);
    assert!(b.get_on());
}

/// A label the row cuts short comes up whole at the pointer after a
/// rest, greyed or not; one that fits says nothing; and a tip the
/// switch has already is what it says, cut or not.
#[test]
fn a_cut_label_comes_up_whole_unless_a_tip_speaks() {
    const WHY: &str = "Not in the lens profile";
    let b = bench(LONG, false);
    b.set_row_width(160.0);
    let p = parts(&b);
    rest_at(&b, left(p.label) + 4.0);
    assert_eq!(b.get_tip_up(), LONG, "the whole label");
    rest_at(&b, right(p.row) + 30.0);
    assert_eq!(b.get_tip_up(), "", "gone on leaving");
    rest_at(&b, left(p.switch) + 4.0);
    assert_eq!(b.get_tip_up(), LONG, "on the switch too");
    rest_at(&b, right(p.row) + 30.0);

    b.set_enabled(false);
    rest_at(&b, left(p.label) + 4.0);
    assert_eq!(b.get_tip_up(), LONG, "greyed, still the whole label");
    rest_at(&b, right(p.row) + 30.0);
    b.set_tip(WHY.into());
    rest_at(&b, left(p.label) + 4.0);
    assert_eq!(b.get_tip_up(), WHY, "the tip, not the label");
    rest_at(&b, right(p.row) + 30.0);

    b.set_tip("".into());
    b.set_enabled(true);
    b.set_label("As shot".into());
    b.set_row_width(300.0);
    let p = parts(&b);
    rest_at(&b, left(p.label) + 4.0);
    assert_eq!(b.get_tip_up(), "", "a label that fits says nothing");
}

/// A screen reader's press on a section's header switch is a click:
/// LENS's flips and asks for a develop, and says on or off as it
/// comes to; the picture's COLOR MIXER, taken over by a black and
/// white, is greyed and flips nothing and asks nothing.
#[test]
fn a_screen_reader_presses_a_section_switch_as_a_click_does() {
    use i_slint_backend_testing::AccessibleRole;
    use std::cell::Cell;
    use std::rc::Rc;
    let app = crate::testing::window(1);
    app.set_panel_tab("Develop".into());
    let asked = Rc::new(Cell::new(0));
    app.on_develop_changed({
        let asked = asked.clone();
        move || asked.set(asked.get() + 1)
    });
    app.on_view_changed({
        let asked = asked.clone();
        move || asked.set(asked.get() + 1)
    });
    let switch = |section: &str| {
        crate::testing::section_bounds(&app, section, "Section::header-switch");
        let e = crate::testing::section_part(&app, section, "Section::header-switch")
            .unwrap_or_else(|| panic!("no switch in {section}"));
        assert_eq!(e.accessible_role(), Some(AccessibleRole::Switch));
        assert_eq!(e.accessible_checkable(), Some(true));
        e
    };

    app.set_lens_enabled(true);
    let lens = switch("LensSection");
    assert_eq!(lens.accessible_checked(), Some(true));
    lens.invoke_accessible_default_action();
    assert!(!app.get_lens_enabled(), "the press flips it");
    assert_eq!(asked.get(), 1, "and asks for a develop");
    assert_eq!(lens.accessible_checked(), Some(false), "and says so");
    // The press took the keys, as a click does: Space flips it back.
    press(&app, " ");
    assert!(app.get_lens_enabled(), "Space after the press");
    assert_eq!(asked.get(), 2);

    app.set_mixer_enabled(true);
    app.set_bw_enabled(true);
    let mixer = switch("MixerSection");
    assert_eq!(mixer.accessible_enabled(), Some(false));
    mixer.invoke_accessible_default_action();
    assert!(app.get_mixer_enabled(), "greyed: no flip");
    assert_eq!(asked.get(), 2, "greyed: no ask");
}
