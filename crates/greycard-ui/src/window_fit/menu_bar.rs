//! Toggle visibility of the in-window menu bar on Linux (View › Menu bar and
//! Ctrl+M), persisting the preference across runs. No-op on macOS and Windows,
//! where the OS owns the menu bar.

use std::rc::Rc;

use slint::ComponentHandle;

use crate::{App, Shared};

/// True on platforms where Slint draws the menu bar inside the window.
pub(crate) const DRAWN: bool = cfg!(not(any(target_os = "macos", windows)));

/// Wire View › Menu bar, Ctrl+M, and the Settings switch to persist `menu_bar_shown`.
/// Startup applies the saved value via [`show_kept`].
pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    app.set_menu_bar_hideable(DRAWN);
    if DRAWN {
        app.set_menu_bar_shown(false);
    }
    let (app_weak, state) = (app.as_weak(), state.clone());
    app.on_menu_bar_changed(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let shown = app.get_menu_bar_shown();
        crate::panel::prefs::keep(&state.borrow(), |s| s.menu_bar_shown = shown);
    });
}

/// Apply the persisted menu-bar visibility at startup.
/// On platforms with a drawn bar, defaults to hidden unless `shown` is true.
pub(crate) fn show_kept(app: &App, shown: bool) {
    app.set_menu_bar_shown(!DRAWN || shown);
}

#[cfg(test)]
mod tests {
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    use super::{DRAWN, show_kept};
    use crate::testing::{folder, press, press_ctrl, state_for, window};

    /// The middles of the drawn Texts reading `words`, top first, each in
    /// its own popup's places.
    fn drawn(app: &crate::App, words: &str) -> Vec<(f32, f32)> {
        slint::platform::update_timers_and_animations();
        let mut found: Vec<_> = ElementHandle::find_by_element_type_name(app, "Text")
            .filter(|e| e.accessible_label().is_some_and(|l| l == words))
            .filter(|e| e.size().width > 0.0)
            .map(|e| {
                let (at, size) = (e.absolute_position(), e.size());
                (at.x + size.width / 2.0, at.y + size.height / 2.0)
            })
            .collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found
    }

    /// Click a drawn Text element with the given label (menu bar item or open popup row).
    fn click_text(app: &crate::App, title: &str) {
        slint::platform::update_timers_and_animations();
        let e = ElementHandle::find_by_element_type_name(app, "Text")
            .find(|e| e.accessible_label().is_some_and(|l| l == title) && e.size().width > 0.0)
            .unwrap_or_else(|| panic!("no {title:?} drawn"));
        e.mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    /// Open the drawn bar's menu `title`.
    fn open_menu(app: &crate::App, title: &str) {
        click_text(app, title);
    }

    /// Advance timers so deferred menu-close focus restoration runs.
    fn after_pick() {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
        slint::platform::update_timers_and_animations();
    }

    /// Whether the open menu shows a check beside its item `title`.
    fn checked_in_menu(app: &crate::App, title: &str) -> bool {
        let (_, y) = drawn(app, title)[0];
        drawn(app, "\u{2713}")
            .iter()
            .any(|&(_, cy)| (cy - y).abs() < 4.0)
    }

    #[test]
    fn ctrl_m_hides_the_drawn_menu_bar_and_brings_it_back() {
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        app.set_menu_bar_hideable(true);
        app.set_menu_bar_shown(true);
        press_ctrl(&app, "m");
        assert!(!app.get_menu_bar_shown());
        press_ctrl(&app, "m");
        assert!(app.get_menu_bar_shown());
    }

    #[test]
    fn ctrl_m_does_nothing_where_the_bar_is_the_systems() {
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        app.set_menu_bar_hideable(false);
        app.set_menu_bar_shown(true);
        press_ctrl(&app, "m");
        assert!(app.get_menu_bar_shown());
    }

    #[test]
    fn ctrl_m_does_nothing_under_a_sheet() {
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        app.set_menu_bar_hideable(true);
        app.set_menu_bar_shown(true);
        app.set_settings_open(true);
        press_ctrl(&app, "m");
        assert!(app.get_menu_bar_shown());
    }

    #[test]
    fn a_hidden_bar_leaves_the_other_chords_working() {
        let app = window(6);
        let (_state, _worker) = state_for(&app, folder(6));
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_hideable(true);
        app.set_menu_bar_shown(true);
        app.invoke_select(1);
        assert!(!drawn(&app, &crate::tr!("menu" => "View")).is_empty());
        press_ctrl(&app, "m");
        assert!(!app.get_menu_bar_shown());
        assert!(drawn(&app, &crate::tr!("menu" => "View")).is_empty());
        press_ctrl(&app, "a");
        assert_eq!(app.get_set_count(), 6);
    }

    #[test]
    fn the_kept_choice_hides_the_bar_only_where_it_is_drawn() {
        let app = window(2);
        show_kept(&app, false);
        assert_eq!(app.get_menu_bar_shown(), !DRAWN);
        show_kept(&app, true);
        assert!(app.get_menu_bar_shown());
    }

    /// Clicking an item in the drawn menu bar must activate it (requires
    /// `menu-live` not to dirty open menu entries), and its checkmark must keep
    /// following changes made via keys afterwards.
    #[test]
    fn clicking_a_drawn_menu_item_activates_it_and_keeps_its_check_in_sync() {
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_shown(true);
        assert!(!app.get_strip_hidden());

        open_menu(&app, &crate::tr!("menu" => "View"));
        click_text(&app, &crate::tr!("Filmstrip"));
        assert!(checked_in_menu(&app, &crate::tr!("Show filmstrip")));
        click_text(&app, &crate::tr!("Show filmstrip"));
        after_pick();
        assert!(app.get_strip_hidden());

        // Toggle back via F6 (outside the menu) and confirm the checkmark follows.
        press(&app, Key::F6);
        assert!(!app.get_strip_hidden());
        open_menu(&app, &crate::tr!("menu" => "View"));
        click_text(&app, &crate::tr!("Filmstrip"));
        assert!(checked_in_menu(&app, &crate::tr!("Show filmstrip")));
    }

    /// Frame > Rating sets the stars its item names, though a rating
    /// key pressed again is set to clear them.
    #[test]
    fn the_frame_menus_stars_never_toggle() {
        let app = window(2);
        let (state, _worker) = state_for(&app, folder(2));
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_shown(true);
        app.set_rating_key_clears(true);
        app.invoke_rating_key_clears_changed();
        app.invoke_select(0);
        let pick = |item: &str| {
            open_menu(&app, &crate::tr!("menu" => "Frame"));
            click_text(&app, &crate::tr!("Rating"));
            click_text(&app, item);
            after_pick();
            state.borrow().sidecars[0].meta.rating
        };
        assert_eq!(pick("3 stars"), 3);
        assert_eq!(pick("3 stars"), 3, "set again, not cleared");
        assert_eq!(pick("No stars"), 0);
        // The window has the keys again, and the key does clear.
        press(&app, "3");
        assert_eq!(state.borrow().sidecars[0].meta.rating, 3);
        press(&app, "3");
        assert_eq!(state.borrow().sidecars[0].meta.rating, 0);
    }

    /// View > Filmstrip updates layout and display options, persists changes,
    /// stays in sync with external changes, and disables while a modal sheet is open.
    #[test]
    fn the_view_menu_sets_the_filmstrips_look() {
        use crate::{StripLook, StripTiling};
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        let kept = std::rc::Rc::new(std::cell::Cell::new(0));
        app.global::<StripLook>().on_chosen({
            let kept = kept.clone();
            move || kept.set(kept.get() + 1)
        });
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_shown(true);
        let filmstrip = || {
            open_menu(&app, &crate::tr!("menu" => "View"));
            click_text(&app, &crate::tr!("Filmstrip"));
        };

        filmstrip();
        assert!(checked_in_menu(&app, &crate::tr!("Flexible-width tiles")));
        assert!(!checked_in_menu(&app, &crate::tr!("Edge-to-edge")));
        click_text(&app, &crate::tr!("Edge-to-edge"));
        after_pick();
        assert_eq!(app.global::<StripLook>().get_tiling(), StripTiling::Fitted);
        assert_eq!(kept.get(), 1, "kept as it was picked");
        // The keys are the window's again after a pick from the submenu.
        press(&app, Key::F7);
        assert!(app.get_left_hidden(), "F7 reaches the window");
        press(&app, Key::F7);

        filmstrip();
        assert!(checked_in_menu(&app, &crate::tr!("Edge-to-edge")));
        assert!(!checked_in_menu(&app, &crate::tr!("Flexible-width tiles")));
        click_text(&app, &crate::tr!("Divider lines"));
        after_pick();
        assert!(!app.global::<StripLook>().get_dividers());

        // Changes made outside the menu bar (context menu or Settings) sync checkmarks.
        app.global::<StripLook>().set_tiling(StripTiling::Even);
        app.global::<StripLook>().set_dividers(true);
        filmstrip();
        assert!(checked_in_menu(&app, &crate::tr!("Fixed-width tiles")));
        assert!(!checked_in_menu(&app, &crate::tr!("Edge-to-edge")));
        assert!(checked_in_menu(&app, &crate::tr!("Divider lines")));

        // Opening a modal sheet disables View > Filmstrip so it cannot steal focus.
        press(&app, Key::Escape);
        app.set_settings_open(true);
        open_menu(&app, &crate::tr!("menu" => "View"));
        click_text(&app, &crate::tr!("Filmstrip"));
        assert!(
            drawn(&app, &crate::tr!("Fixed-width tiles")).is_empty(),
            "View > Filmstrip submenu should not open while a modal sheet is open"
        );
    }

    /// View > Grid options sets what the grid's cells show, persists each
    /// pick, and stays in sync with a change made elsewhere.
    #[test]
    fn the_view_menu_sets_the_grids_look() {
        use crate::{GridLook, RatingsAndFlagsDisplay};
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        let kept = std::rc::Rc::new(std::cell::Cell::new(0));
        app.global::<GridLook>().on_chosen({
            let kept = kept.clone();
            move || kept.set(kept.get() + 1)
        });
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_shown(true);
        let options = || {
            open_menu(&app, &crate::tr!("menu" => "View"));
            click_text(&app, &crate::tr!("Grid options"));
        };

        options();
        assert!(checked_in_menu(&app, &crate::tr!("File names")));
        assert!(checked_in_menu(&app, &crate::tr!("Edit badges")));
        assert!(!checked_in_menu(&app, &crate::tr!("Divider lines")));
        click_text(&app, &crate::tr!("File names"));
        after_pick();
        assert!(!app.global::<GridLook>().get_names());
        assert_eq!(kept.get(), 1, "kept as it was picked");
        // The keys are the window's again after a pick from the submenu.
        press(&app, Key::F7);
        assert!(app.get_left_hidden(), "F7 reaches the window");
        press(&app, Key::F7);

        options();
        assert!(!checked_in_menu(&app, &crate::tr!("File names")));
        click_text(&app, &crate::tr!("Ratings and flags"));
        assert!(checked_in_menu(&app, &crate::tr!("Below the frame")));
        click_text(&app, &crate::tr!("On the frame"));
        after_pick();
        assert_eq!(
            app.global::<GridLook>().get_ratings(),
            RatingsAndFlagsDisplay::Photo
        );
        assert_eq!(kept.get(), 2);
        // The filmstrip's look is its own.
        assert!(app.global::<crate::StripLook>().get_names());

        // A change made outside the menu bar (a cell's menu or Settings)
        // moves the checkmarks.
        app.global::<GridLook>().set_names(true);
        app.global::<GridLook>().set_marks(false);
        options();
        assert!(checked_in_menu(&app, &crate::tr!("File names")));
        assert!(!checked_in_menu(&app, &crate::tr!("Edit badges")));
    }

    /// A clean Alt tap reveals a hidden drawn menu bar, a second tap or Esc
    /// hides it, and Alt chords, long holds, or mouse presses do not trigger it.
    #[test]
    fn alt_tap_peeks_a_hidden_drawn_menu_bar() {
        let app = window(2);
        let (_state, _worker) = state_for(&app, Vec::new());
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_hideable(true);
        app.set_menu_bar_shown(false);
        assert!(drawn(&app, &crate::tr!("menu" => "View")).is_empty());

        // Clean Alt tap shows the bar.
        press(&app, Key::Alt);
        assert!(app.get_menu_peek());
        assert!(!drawn(&app, &crate::tr!("menu" => "View")).is_empty());

        // Second Alt tap hides it.
        press(&app, Key::Alt);
        assert!(!app.get_menu_peek());
        assert!(drawn(&app, &crate::tr!("menu" => "View")).is_empty());

        // Alt+Left cancels the tap and does not peek.
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Alt.into(),
        });
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::LeftArrow.into(),
        });
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::LeftArrow.into(),
        });
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Alt.into(),
        });
        assert!(!app.get_menu_peek());

        // Holding Alt past 500 ms cancels the tap.
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Alt.into(),
        });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(600));
        slint::platform::update_timers_and_animations();
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Alt.into(),
        });
        assert!(!app.get_menu_peek());

        // Alt + mouse press cancels the tap.
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Alt.into(),
        });
        app.invoke_alt_peek_cancel(false);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Alt.into(),
        });
        assert!(!app.get_menu_peek());

        // Esc dismisses an active peek.
        press(&app, Key::Alt);
        assert!(app.get_menu_peek());
        press(&app, Key::Escape);
        assert!(!app.get_menu_peek());
    }

    /// Open the drawn bar's `menu`th menu by a click on its title.
    fn bar_open(app: &crate::App, menu: usize) -> f32 {
        let bar: Vec<_> = ElementHandle::find_by_element_type_name(app, "MenuBarItem").collect();
        let (at, size) = (bar[menu].absolute_position(), bar[menu].size());
        crate::testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        slint::platform::update_timers_and_animations();
        at.x
    }

    /// The open menu's row reading `title`. Slint's menu rows carry no
    /// ids, so this one goes by the catalog's words.
    fn bar_row(app: &crate::App, title: &str) -> ElementHandle {
        ElementHandle::find_by_element_type_name(app, "MenuItem")
            .find(|e| {
                e.query_descendants()
                    .match_accessible_label(crate::i18n::text(title))
                    .find_first()
                    .is_some()
            })
            .unwrap_or_else(|| panic!("no {title:?} in the menu"))
    }

    /// Click the open menu's row `title`, the menu opened at `x`.
    fn bar_pick(app: &crate::App, x: f32, title: &str) {
        let row = bar_row(app, title);
        let (p, s) = (row.absolute_position(), row.size());
        let top = ElementHandle::find_by_element_type_name(app, "MenuBarItem")
            .next()
            .map(|e| e.absolute_position().y + e.size().height)
            .unwrap_or_default();
        crate::testing::click(app, x + p.x + s.width / 2.0, top + p.y + s.height / 2.0);
        slint::platform::update_timers_and_animations();
    }

    /// Open the drawn bar's `menu`th menu and click its row `title`.
    fn bar_click(app: &crate::App, menu: usize, title: &str) {
        let x = bar_open(app, menu);
        bar_pick(app, x, title);
    }

    /// A window of five frames, the second open, its menu bar drawn.
    fn drawn_bar() -> (
        crate::App,
        std::rc::Rc<crate::Shared>,
        std::rc::Rc<crate::worker::Worker>,
    ) {
        let app = window(5);
        app.window().set_size(slint::LogicalSize::new(
            1500.0,
            950.0 + crate::testing::STRIP_BAR,
        ));
        let (state, worker) = state_for(&app, folder(5));
        app.invoke_select(1);
        app.set_menu_bar_drawn(true);
        app.set_menu_bar_shown(true);
        slint::platform::update_timers_and_animations();
        (app, state, worker)
    }

    type Count = std::rc::Rc<std::cell::Cell<u32>>;

    /// Counts of Undo and of Reset to original as they run.
    fn counters(app: &crate::App) -> (Count, Count) {
        let undos = Count::default();
        let u = undos.clone();
        app.on_undo(move || u.set(u.get() + 1));
        let resets = Count::default();
        let r = resets.clone();
        app.on_menu_reset(move || r.set(r.get() + 1));
        (undos, resets)
    }

    /// The Exposure slider's value field given the keys, typed into
    /// with `typed`, and let go of by Enter with `enter`.
    fn field_had_the_keys(app: &crate::App, typed: bool, enter: bool) {
        let (x, y) = crate::testing::slider_label(app, "LightSection::exposure");
        crate::testing::click(app, x, y);
        let (at, size) = crate::testing::slider_field(app, "LightSection::exposure");
        crate::testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        if typed {
            crate::testing::type_text(app, "1");
        }
        if enter {
            press(app, Key::Return);
        }
        slint::platform::update_timers_and_animations();
    }

    /// Time enough for the bar's held copies to catch up once its menu
    /// is gone (`bar-held`).
    fn held_out() {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(150));
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn a_drawn_menu_s_items_run_by_a_click() {
        let (app, _state, _worker) = drawn_bar();
        let (undos, resets) = counters(&app);
        bar_click(&app, 1, "Undo");
        assert_eq!(undos.get(), 1, "Undo by a click");
        bar_click(&app, 2, "Reset to original");
        assert_eq!(resets.get(), 1, "Reset by a click");
    }

    #[test]
    fn a_click_after_a_slider_had_the_keys_lands() {
        let (app, _state, _worker) = drawn_bar();
        let (_undos, resets) = counters(&app);
        let (x, y) = crate::testing::slider_label(&app, "LightSection::exposure");
        crate::testing::click(&app, x, y);
        bar_click(&app, 2, "Reset to original");
        assert_eq!(resets.get(), 1);
    }

    /// A menu opened from a text field: the field lets go of the keys
    /// as it opens, which changed its items under the pointer, and the
    /// first pick landed on nothing.
    #[test]
    fn the_first_pick_lands_after_a_text_field_had_the_keys() {
        for (typed, enter) in [(false, false), (true, false), (true, true)] {
            let (app, _state, _worker) = drawn_bar();
            let (_undos, resets) = counters(&app);
            field_had_the_keys(&app, typed, enter);
            bar_click(&app, 2, "Reset to original");
            assert_eq!(
                resets.get(),
                1,
                "typed {typed}, Enter {enter}: the first pick"
            );
            bar_click(&app, 2, "Reset to original");
            assert_eq!(resets.get(), 2, "typed {typed}, Enter {enter}: the second");
        }
    }

    /// Undo in a menu opened from a text field stays off, as the field
    /// had it: Ctrl+Z there was the field's own. Read off the items'
    /// own `bar-frame-keys`, since a row moved under a click would keep
    /// Undo from running too. The next menu has it.
    #[test]
    fn undo_in_a_menu_opened_from_a_field_is_the_fields() {
        use crate::panel::side_buttons::popups;
        let (app, _state, _worker) = drawn_bar();
        let (undos, _resets) = counters(&app);
        field_had_the_keys(&app, true, false);
        let x = bar_open(&app, 1);
        assert!(!app.get_bar_frame_keys(), "off as the menu opened");
        bar_pick(&app, x, "Undo");
        assert!(!app.get_bar_frame_keys(), "off while the menu is up");
        assert_eq!(undos.get(), 0);
        assert_eq!(popups(&app), 1, "an item that is off leaves its menu up");
        press(&app, Key::Escape);
        assert_eq!(popups(&app), 0);
        held_out();
        assert!(app.get_bar_frame_keys(), "on once the menu is gone");
        bar_click(&app, 1, "Undo");
        assert_eq!(undos.get(), 1, "on in the next menu");
    }

    /// A job ending while a menu is up leaves its rows where they are.
    #[test]
    fn a_job_ending_under_an_open_menu_loses_no_click() {
        let (app, _state, _worker) = drawn_bar();
        let (_undos, resets) = counters(&app);
        let x = bar_open(&app, 2);
        app.set_jobs_any(true);
        slint::platform::update_timers_and_animations();
        bar_pick(&app, x, "Reset to original");
        assert_eq!(resets.get(), 1);
    }

    /// The selection's brackets counted while the menu is up leaves its
    /// rows where they are.
    #[test]
    fn brackets_found_under_an_open_menu_lose_no_click() {
        let (app, _state, _worker) = drawn_bar();
        let (_undos, resets) = counters(&app);
        let x = bar_open(&app, 2);
        app.set_menu_brackets(2);
        slint::platform::update_timers_and_animations();
        bar_pick(&app, x, "Reset to original");
        assert_eq!(resets.get(), 1);
    }

    /// Recently opened changing under an open menu (a folder chosen
    /// from it opens up to 3 s later, off the window's thread) leaves the
    /// menu's rows where they are: a row added, or the open one moved.
    /// The bar's own rows catch up once the menu is gone.
    #[test]
    fn the_recent_folders_changing_under_an_open_menu_lose_no_click() {
        use slint::Model;
        for open in [false, true] {
            let (app, state, _worker) = drawn_bar();
            state.borrow_mut().views.recent.folders = vec!["/nowhere/a".into()];
            crate::panel::recent::show(&state.borrow(), &app);
            held_out();
            let asked = Count::default();
            let a = asked.clone();
            app.on_import_asked(move || a.set(a.get() + 1));
            let x = bar_open(&app, 0);
            {
                let mut st = state.borrow_mut();
                if open {
                    st.views.recent.open = Some("/nowhere/a".into());
                } else {
                    st.views.recent.folders.push("/nowhere/b".into());
                }
            }
            crate::panel::recent::show(&state.borrow(), &app);
            slint::platform::update_timers_and_animations();
            bar_pick(&app, x, "Import from a card or folder...");
            assert_eq!(asked.get(), 1, "open {open}: the pick under a change");
            held_out();
            let st = state.borrow();
            let recent = &st.views.recent;
            assert!(
                recent.bar_rows.iter().eq(recent.rows.iter()),
                "open {open}: caught up"
            );
        }
    }

    /// Sync settings is off with a tool in hand, as Ctrl+Shift+S is: a
    /// click on it leaves its menu up, as on any item that is off.
    #[test]
    fn sync_settings_is_off_with_a_tool_in_hand() {
        use crate::panel::side_buttons::popups;
        let (app, _state, _worker) = drawn_bar();
        press_ctrl(&app, "a");
        assert_eq!(app.get_set_count(), 5);
        app.set_picking("white".into());
        slint::platform::update_timers_and_animations();
        bar_click(&app, 2, "Sync settings...");
        assert_eq!(popups(&app), 1, "off with a pick in hand");
        press(&app, Key::Escape);
        app.set_picking("".into());
        held_out();
        bar_click(&app, 2, "Sync settings...");
        assert_eq!(popups(&app), 0, "on with the pick put down");
    }
}
