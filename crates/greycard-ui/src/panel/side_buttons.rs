//! A mouse's back and forward side buttons over the whole window.
//!
//! Slint hands a press to the topmost TouchArea under the pointer,
//! whatever the button, and nothing beneath it hears it, so no element
//! of ours sees a side button everywhere: over the picture the viewport
//! has it, over the strip a cell, over a pane a slider. We read the
//! window's own events instead, before Slint routes them, and ask the
//! window (`side-button`) whether to take the press. A press goes back
//! or forward through the screens shown (`panel::visited`) in every
//! module and view. The Mouse side buttons setting (`side-buttons`)
//! changes only the Loupe and Compare: with "Frame" a press there steps
//! to the previous or next frame as the arrow keys do, and with Alt
//! held a press there steps whatever the setting. Handled presses
//! and their matching releases are consumed, while unhandled presses
//! (under a sheet, menu, or text field) propagate to Slint.
//!
//! We act on the press, as the keys for the same actions do. A button
//! does not repeat, and a second press without a release in between is
//! not taken again.
//!
//! The same hook keeps the window's `menu-up` with Slint's own popups
//! before each event goes on (`menu_up`), so a menu opened while a text
//! box had the focus holds the step here and every surface's press.
//! It also tells the stall watch (`stall`) what it hears, and ends a
//! develop slider's hold after the left button's release or as the
//! window loses the focus (`edit::hold_ends`), whichever slider is left
//! to hear it. The hook is
//! installed by `window_events`, which holds the window's frames while
//! it is minimized as well.

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;
use slint::winit_030::EventResult;
use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};

use crate::App;

/// What the side buttons have heard: each button held, and whether its
/// press was taken; Shift and Alt as the keyboard last reported them.
#[derive(Debug, Default)]
pub(crate) struct SideButtons {
    held: [bool; 2],
    taken: [bool; 2],
    shift: bool,
    alt: bool,
    /// The left button was let go, and a slider's hold is still to end
    /// with it unless the slider has ended it.
    released: Rc<Cell<bool>>,
    /// Logical cursor y from the latest pointer move, used to detect clicks
    /// outside a peeking menu bar.
    cursor_y: f32,
}

impl SideButtons {
    /// One of the window's events: a side button's press or release,
    /// or a change of the modifiers. PreventDefault for a press the
    /// window took and for that press's release.
    pub(crate) fn event(&mut self, app: &App, event: &WindowEvent) -> EventResult {
        menu_up(app);
        heard(event);
        crate::keys::menu_repeat::heard(event);
        // Before a press that comes ahead of the timer takes a hold of
        // its own.
        if self.released.take() {
            crate::panel::edit::hold_ends(app);
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_y = position.y as f32 / app.window().scale_factor();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.shift = m.state().shift_key();
                self.alt = m.state().alt_key();
            }
            // A wheel turned with Alt held makes no tap of Alt: the
            // drawn menu bar does not peek at its release.
            WindowEvent::MouseWheel { .. } => {
                app.invoke_alt_peek_cancel(false);
            }
            // A button held as the window lost the keyboard may never
            // report its release here. What its press was is kept: a
            // release that does come still goes with its press.
            WindowEvent::Focused(false) => {
                self.held = [false; 2];
                // Modifiers let go elsewhere are never reported here.
                self.shift = false;
                self.alt = false;
                crate::panel::edit::hold_ends(app);
                app.invoke_alt_peek_cancel(true);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if *state == ElementState::Pressed {
                    app.invoke_alt_peek_cancel(self.cursor_y > app.get_bar_h());
                }
                // Not ours, but the section drags': a left release ends
                // any that no header in hand will end (app.slint,
                // `section-release-seen`). It goes on to Slint as ever.
                // So does a develop slider's hold, whose slider may have
                // gone with a sheet or a tab before it heard the release;
                // but once the release has gone on: Slint keeps the last
                // moves back until it, and they are still the drag's.
                if *button == MouseButton::Left && *state == ElementState::Released {
                    app.invoke_section_release_seen();
                    // Refresh menu-bar state in case a panel button changed
                    // selection facts without changing the active photo.
                    app.invoke_bar_refresh();
                    self.released.set(true);
                    let (released, app) = (self.released.clone(), app.as_weak());
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if released.take()
                            && let Some(app) = app.upgrade()
                        {
                            crate::panel::edit::hold_ends(&app);
                        }
                    });
                }
                let i = match button {
                    MouseButton::Back => 0,
                    MouseButton::Forward => 1,
                    _ => return EventResult::Propagate,
                };
                let taken = match state {
                    ElementState::Pressed if !self.held[i] => {
                        self.held[i] = true;
                        self.taken[i] = app.invoke_side_button(i == 0, self.shift, self.alt);
                        self.taken[i]
                    }
                    ElementState::Pressed => self.taken[i],
                    ElementState::Released => {
                        self.held[i] = false;
                        std::mem::take(&mut self.taken[i])
                    }
                };
                if taken {
                    return EventResult::PreventDefault;
                }
            }
            _ => {}
        }
        EventResult::Propagate
    }
}

/// The window's `menu-up` set from Slint's own list of its popups: a
/// context menu, a sub-menu, or a combo box's list up, tooltips not
/// counting. The keys' focus says so only when they had it as the
/// menu opened; a menu opened from a text box or a slider took the
/// focus from that instead. Called before each of the window's events
/// is dispatched, so every surface asking `menu-shown` on that event
/// has the answer as it stands; it lags a close only until the next
/// event, and nothing reads it between.
pub(crate) fn menu_up(app: &App) {
    let up = popups(app) > 0;
    if app.get_menu_up() != up {
        app.set_menu_up(up);
    }
}

/// How many of Slint's popups are up on `app`'s window, tooltips not
/// counting.
pub(crate) fn popups(app: &App) -> usize {
    use slint::private_unstable_api::re_exports::{WindowInner, WindowKind};
    WindowInner::from_pub(app.window())
        .active_popups()
        .iter()
        .filter(|p| !matches!(p.window_kind, WindowKind::ToolTip))
        .count()
}

/// What the stall watch (`stall`) hears of the window's events: the
/// presses, the redraws winit delivers, and the focus and occlusion.
fn heard(event: &WindowEvent) {
    use crate::panel::stall;
    let now = std::time::Instant::now;
    match event {
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        } => stall::pressed(now()),
        WindowEvent::RedrawRequested => stall::redraw_delivered(now()),
        WindowEvent::Focused(on) => stall::focused(*on, now()),
        WindowEvent::Occluded(on) => stall::occluded(*on, now()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use slint::platform::{Key, PointerEventButton};
    use slint::winit_030::winit::event::{DeviceId, Modifiers};
    use slint::winit_030::winit::keyboard::ModifiersState;

    use super::*;
    use crate::testing::{click_with, folder, press, state_for, window};

    fn button(state: ElementState, back: bool) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: if back {
                MouseButton::Back
            } else {
                MouseButton::Forward
            },
        }
    }

    /// A click of a side button as winit reports it: what the window's
    /// events did with the press and with the release.
    fn side(b: &mut SideButtons, app: &App, back: bool) -> (bool, bool) {
        let prevented = |r| matches!(r, EventResult::PreventDefault);
        let down = prevented(b.event(app, &button(ElementState::Pressed, back)));
        let up = prevented(b.event(app, &button(ElementState::Released, back)));
        (down, up)
    }

    /// A window whose side buttons are on their default, back and
    /// forward. Counts the back and forward requests instead of acting
    /// on them, and counts frame steps too.
    fn visits_of(app: &App) -> (Rc<RefCell<Vec<bool>>>, Rc<RefCell<usize>>) {
        assert_eq!(app.get_side_buttons(), "Back and forward");
        let visits = Rc::new(RefCell::new(Vec::new()));
        let seen = visits.clone();
        app.on_visit(move |back| seen.borrow_mut().push(back));
        let steps = Rc::new(RefCell::new(0));
        let seen = steps.clone();
        app.on_step(move |_, _| *seen.borrow_mut() += 1);
        (visits, steps)
    }

    fn steps_of(app: &App) -> Rc<RefCell<Vec<(i32, bool)>>> {
        let steps = Rc::new(RefCell::new(Vec::new()));
        let seen = steps.clone();
        app.on_step(move |by, extend| seen.borrow_mut().push((by, extend)));
        steps
    }

    /// Set to "Frame", the buttons step frames in the Loupe like the
    /// arrow keys, taken with their release, and Shift extends the
    /// selection as it does with an arrow key. A held button steps once,
    /// even if its press arrives twice.
    #[test]
    fn set_to_frame_they_step_in_the_loupe() {
        let app = window(5);
        app.set_side_buttons("Frame".into());
        let steps = steps_of(&app);
        let mut b = SideButtons::default();
        app.set_culling(true);
        assert_eq!(side(&mut b, &app, true), (true, true));
        assert_eq!(side(&mut b, &app, false), (true, true));
        // The arrows, for the record of what the buttons match.
        press(&app, Key::LeftArrow);
        press(&app, Key::RightArrow);
        assert_eq!(
            *steps.borrow(),
            [(-1, false), (1, false), (-1, false), (1, false)]
        );
        steps.borrow_mut().clear();
        b.event(
            &app,
            &WindowEvent::ModifiersChanged(Modifiers::from(ModifiersState::SHIFT)),
        );
        side(&mut b, &app, false);
        b.event(
            &app,
            &WindowEvent::ModifiersChanged(Modifiers::from(ModifiersState::empty())),
        );
        side(&mut b, &app, true);
        assert_eq!(*steps.borrow(), [(1, true), (-1, false)]);
        steps.borrow_mut().clear();
        let prevented = |r| matches!(r, EventResult::PreventDefault);
        assert!(prevented(
            b.event(&app, &button(ElementState::Pressed, true))
        ));
        assert!(prevented(
            b.event(&app, &button(ElementState::Pressed, true))
        ));
        assert!(prevented(
            b.event(&app, &button(ElementState::Released, true))
        ));
        assert_eq!(*steps.borrow(), [(-1, false)]);
        // The Cull of a developed frame too.
        app.set_culling(false);
        app.set_cull_developed(true);
        side(&mut b, &app, false);
        assert_eq!(*steps.borrow(), [(-1, false), (1, false)]);
        // Not under a sheet, and not while a slider has the keys.
        app.set_keys_open(true);
        assert_eq!(side(&mut b, &app, true), (false, false), "a sheet");
        app.set_keys_open(false);
        let sliders = app.global::<crate::SliderKeys>();
        sliders.set_holder(1);
        assert_eq!(side(&mut b, &app, true), (false, false), "a slider");
        sliders.set_holder(0);
        assert_eq!(steps.borrow().len(), 2);
    }

    /// Set to "Frame", the buttons step frames only in the Loupe and
    /// Compare. In Develop, the Library grid, and the lightbox they go
    /// back and forward, as with the default.
    #[test]
    fn set_to_frame_they_go_back_and_forward_out_of_the_loupe_and_compare() {
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        let (visits, _) = visits_of(&app);
        app.set_side_buttons("Frame".into());
        let steps = steps_of(&app);
        let mut b = SideButtons::default();
        assert_eq!(side(&mut b, &app, true), (true, true), "Develop");
        press(&app, "g");
        assert!(app.get_grid_open());
        assert_eq!(side(&mut b, &app, false), (true, true), "the grid");
        press(&app, "l");
        assert!(app.get_lightbox());
        assert_eq!(side(&mut b, &app, true), (true, true), "the lightbox");
        press(&app, "l");
        // Cull with the grid over it is the grid.
        app.set_culling(true);
        assert!(app.get_grid_open());
        assert_eq!(side(&mut b, &app, false), (true, true), "Cull's grid");
        assert_eq!(*visits.borrow(), [true, false, true, false]);
        assert!(steps.borrow().is_empty());
        // Compare steps the frames, as the Loupe does.
        app.set_grid_open(false);
        app.set_compare(2);
        assert_eq!(app.get_library_view(), "compare");
        assert_eq!(side(&mut b, &app, false), (true, true), "Compare");
        assert_eq!(*steps.borrow(), [(1, false)]);
        assert_eq!(visits.borrow().len(), 4);
    }

    /// At the ends of the list, the buttons match the arrow keys: back on
    /// the first frame and forward on the last are no-ops, and each step
    /// lands on the same frame as the arrow keys.
    #[test]
    fn the_ends_hold_as_the_arrows_do() {
        let app = window(3);
        let (_state, _worker) = state_for(&app, folder(3));
        let mut b = SideButtons::default();
        app.set_side_buttons("Frame".into());
        app.set_culling(true);
        app.set_selected(0);
        side(&mut b, &app, true);
        assert_eq!(app.get_selected(), 0, "back on the first");
        side(&mut b, &app, false);
        assert_eq!(app.get_selected(), 1);
        side(&mut b, &app, false);
        side(&mut b, &app, false);
        assert_eq!(app.get_selected(), 2, "forward on the last");
        // The arrow keys from the same position land on the same frame.
        press(&app, Key::RightArrow);
        assert_eq!(app.get_selected(), 2);
        side(&mut b, &app, true);
        press(&app, Key::LeftArrow);
        assert_eq!(app.get_selected(), 0);
        press(&app, Key::LeftArrow);
        assert_eq!(app.get_selected(), 0);
    }

    /// By default the buttons navigate history in every module and view
    /// (Develop, Library's grid, Loupe, Compare, and lightbox) without
    /// stepping frames. A held button fires once even if duplicate
    /// press events arrive.
    #[test]
    fn back_and_forward_are_the_same_in_every_view() {
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        let (visits, steps) = visits_of(&app);
        let mut b = SideButtons::default();
        assert_eq!(side(&mut b, &app, true), (true, true), "Develop");
        press(&app, "g");
        assert!(app.get_grid_open());
        assert_eq!(side(&mut b, &app, false), (true, true), "the grid");
        press(&app, "l");
        assert!(app.get_lightbox());
        assert_eq!(side(&mut b, &app, true), (true, true), "the lightbox");
        press(&app, "l");
        app.set_culling(true);
        app.set_grid_open(false);
        assert_eq!(app.get_library_view(), "loupe");
        assert_eq!(side(&mut b, &app, false), (true, true), "the Loupe");
        app.set_compare(2);
        assert_eq!(app.get_library_view(), "compare");
        assert_eq!(side(&mut b, &app, true), (true, true), "Compare");
        app.set_compare(1);
        assert_eq!(*visits.borrow(), [true, false, true, false, true]);
        assert_eq!(*steps.borrow(), 0, "no photo stepped");
        visits.borrow_mut().clear();
        let prevented = |r| matches!(r, EventResult::PreventDefault);
        assert!(prevented(
            b.event(&app, &button(ElementState::Pressed, true))
        ));
        assert!(prevented(
            b.event(&app, &button(ElementState::Pressed, true))
        ));
        assert!(prevented(
            b.event(&app, &button(ElementState::Released, true))
        ));
        assert_eq!(*visits.borrow(), [true]);
        // Other buttons go to Slint as before.
        let other = WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        };
        assert!(matches!(b.event(&app, &other), EventResult::Propagate));
    }

    /// Even without winit window events (as in the testing backend), side
    /// button presses over a grid cell still trigger navigation through
    /// Slint's pointer handler.
    #[test]
    fn the_grid_s_own_press_asks_too() {
        use i_slint_backend_testing::ElementHandle;
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        let (visits, steps) = visits_of(&app);
        press(&app, "g");
        app.invoke_grid_range(0.0, 773.0, 8, 0.0);
        let cell = ElementHandle::find_by_element_id(&app, "GridSheet::ct")
            .next()
            .expect("a cell on the sheet");
        let (at, size) = (cell.absolute_position(), cell.size());
        click_with(
            &app,
            PointerEventButton::Back,
            at.x + size.width / 2.0,
            at.y + size.height / 2.0,
        );
        assert_eq!(*visits.borrow(), [true]);
        assert_eq!(*steps.borrow(), 0);
    }

    /// A sheet, a menu, or a text field on top: nothing is asked for
    /// underneath, and the press is left to what is on top.
    #[test]
    fn a_sheet_menu_or_field_on_top_keeps_the_screen() {
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let (visits, _steps) = visits_of(&app);
        let mut b = SideButtons::default();
        app.set_culling(true);
        app.set_keys_open(true);
        assert_eq!(side(&mut b, &app, true), (false, false), "the keys sheet");
        app.set_keys_open(false);
        app.set_export_open(true);
        assert_eq!(side(&mut b, &app, false), (false, false), "export");
        app.set_export_open(false);
        app.global::<crate::Typing>().set_boxes(1);
        assert_eq!(side(&mut b, &app, true), (false, false), "a text box");
        app.global::<crate::Typing>().set_boxes(0);
        app.global::<crate::Typing>().set_editing(true);
        assert_eq!(side(&mut b, &app, true), (false, false), "a typed value");
        app.global::<crate::Typing>().set_editing(false);
        let sliders = app.global::<crate::SliderKeys>();
        sliders.set_holder(1);
        assert_eq!(side(&mut b, &app, true), (false, false), "a slider");
        sliders.set_holder(0);
        assert!(visits.borrow().is_empty());
        // The frame menu up over the strip.
        let (x, y) = crate::testing::strip_cell(&app, 1);
        click_with(&app, PointerEventButton::Right, x, y);
        assert!(app.get_menu_up());
        assert_eq!(side(&mut b, &app, true), (false, false), "a menu");
        press(&app, Key::Escape);
        assert!(!app.get_menu_up());
        assert!(visits.borrow().is_empty());
        // With all of them closed, back.
        assert_eq!(side(&mut b, &app, true), (true, true));
        assert_eq!(*visits.borrow(), [true]);
    }

    /// A menu opened while a text box has the focus: the box loses it,
    /// not the keys, so `menu-up` is had from Slint's popups as the
    /// next event comes in, and the press waits for the menu to close.
    /// The help menu is opened as its key opens it, which moves no
    /// focus. The grid's side buttons under a tile's menu are
    /// `tree`'s test.
    #[test]
    fn a_menu_opened_from_a_text_box_holds_the_press() {
        use slint::platform::update_timers_and_animations as settle;
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let (visits, _steps) = visits_of(&app);
        let typing = app.global::<crate::Typing>();
        let popups = || {
            slint::private_unstable_api::re_exports::WindowInner::from_pub(app.window())
                .active_popups()
                .len()
        };
        let mut b = SideButtons::default();
        app.set_culling(true);
        app.set_panel_tab("Cull".into());
        // Library's right panel, which starts closed: opened once the
        // workspace has swapped its folds in.
        settle();
        app.set_right_hidden(false);
        app.invoke_select(1);
        settle();
        let (at, size) = crate::testing::by_id(&app, "MetaSection::title-field");
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle();
        assert_eq!(typing.get_boxes(), 1, "the box has the focus");
        app.set_help_menu_shown(true);
        // The menu is shown from a timer a moment on.
        settle();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(2));
        settle();
        assert_eq!(popups(), 1, "the help menu");
        assert_eq!(typing.get_boxes(), 0, "the menu took the box's focus");
        assert!(!app.get_menu_up(), "the keys never had it to lose");
        assert_eq!(side(&mut b, &app, true), (false, false));
        assert!(app.get_menu_up(), "had from the popups");
        assert!(visits.borrow().is_empty());
        // Once the menu closes, focus returns to the text box, which keeps
        // blocking the press until unfocused.
        press(&app, Key::Escape);
        settle();
        assert_eq!(popups(), 0);
        assert_eq!(typing.get_boxes(), 1, "back to the box");
        assert_eq!(side(&mut b, &app, true), (false, false), "the box");
        assert!(!app.get_menu_up(), "the menu is gone");
        typing.invoke_close_all();
        settle();
        assert_eq!(side(&mut b, &app, true), (true, true));
        assert_eq!(*visits.borrow(), [true]);
    }

    /// A press taken, the window losing the keyboard before its
    /// release (Alt-Tab), and the release coming after all: it goes
    /// with its press, not on to Slint alone.
    #[test]
    fn a_release_after_focus_lost_goes_with_its_press() {
        let app = window(5);
        let (visits, _steps) = visits_of(&app);
        let mut b = SideButtons::default();
        let prevented = |r| matches!(r, EventResult::PreventDefault);
        assert!(prevented(
            b.event(&app, &button(ElementState::Pressed, false))
        ));
        b.event(&app, &WindowEvent::Focused(false));
        assert!(prevented(
            b.event(&app, &button(ElementState::Released, false))
        ));
        // A press after it is a press of its own.
        assert_eq!(side(&mut b, &app, false), (true, true));
        assert_eq!(*visits.borrow(), [false, false]);
    }

    /// A side-button press over the grid is ignored while typing in a text
    /// field, even when it propagates past `SideButtons` to Slint's grid.
    #[test]
    fn side_buttons_over_grid_respect_focused_text_field() {
        use i_slint_backend_testing::ElementHandle;
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        let (visits, _steps) = visits_of(&app);
        press(&app, "g");
        app.invoke_grid_range(0.0, 773.0, 8, 0.0);
        let cell = ElementHandle::find_by_element_id(&app, "GridSheet::ct")
            .next()
            .expect("a cell on the sheet");
        let (at, size) = (cell.absolute_position(), cell.size());
        let typing = app.global::<crate::Typing>();
        typing.set_editing(true);
        click_with(
            &app,
            PointerEventButton::Back,
            at.x + size.width / 2.0,
            at.y + size.height / 2.0,
        );
        assert!(visits.borrow().is_empty(), "ignored while editing");
        typing.set_editing(false);
        typing.set_boxes(1);
        click_with(
            &app,
            PointerEventButton::Back,
            at.x + size.width / 2.0,
            at.y + size.height / 2.0,
        );
        assert!(
            visits.borrow().is_empty(),
            "ignored while a text box has focus"
        );
        typing.set_boxes(0);
        click_with(
            &app,
            PointerEventButton::Back,
            at.x + size.width / 2.0,
            at.y + size.height / 2.0,
        );
        assert_eq!(*visits.borrow(), [true]);
    }

    fn alt(b: &mut SideButtons, app: &App, held: ModifiersState) {
        b.event(app, &WindowEvent::ModifiersChanged(Modifiers::from(held)));
    }

    /// With Alt held the side buttons step the frames in the Loupe and
    /// Compare whatever the setting says, Shift adding; without it they
    /// keep the setting's default, back and forward. Elsewhere Alt
    /// changes nothing.
    #[test]
    fn with_alt_they_step_in_the_loupe_and_compare() {
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        let visits = Rc::new(RefCell::new(Vec::new()));
        let seen = visits.clone();
        app.on_visit(move |back| seen.borrow_mut().push(back));
        let steps = steps_of(&app);
        assert_eq!(app.get_side_buttons(), "Back and forward");
        let mut b = SideButtons::default();
        app.set_culling(true);
        app.set_grid_open(false);
        assert_eq!(app.get_library_view(), "loupe");
        alt(&mut b, &app, ModifiersState::ALT);
        assert_eq!(side(&mut b, &app, false), (true, true), "the Loupe");
        assert_eq!(side(&mut b, &app, true), (true, true));
        alt(&mut b, &app, ModifiersState::ALT | ModifiersState::SHIFT);
        side(&mut b, &app, false);
        app.set_compare(2);
        assert_eq!(app.get_library_view(), "compare");
        alt(&mut b, &app, ModifiersState::ALT);
        assert_eq!(side(&mut b, &app, false), (true, true), "Compare");
        assert_eq!(
            *steps.borrow(),
            [(1, false), (-1, false), (1, true), (1, false)]
        );
        assert!(visits.borrow().is_empty());
        // Without Alt, the setting's back and forward, Shift or not.
        alt(&mut b, &app, ModifiersState::empty());
        side(&mut b, &app, true);
        alt(&mut b, &app, ModifiersState::SHIFT);
        side(&mut b, &app, false);
        assert_eq!(*visits.borrow(), [true, false]);
        assert_eq!(steps.borrow().len(), 4);
        app.set_compare(1);
        // In Develop, the grid, and the lightbox Alt changes nothing.
        alt(&mut b, &app, ModifiersState::ALT);
        app.set_culling(false);
        assert_eq!(side(&mut b, &app, true), (true, true), "Develop");
        press(&app, "g");
        assert!(app.get_grid_open());
        assert_eq!(side(&mut b, &app, false), (true, true), "the grid");
        press(&app, "l");
        assert!(app.get_lightbox());
        assert_eq!(side(&mut b, &app, true), (true, true), "the lightbox");
        assert_eq!(*visits.borrow(), [true, false, true, false, true]);
        assert_eq!(steps.borrow().len(), 4);
    }

    /// Alt with the side buttons stops where the setting's step stops:
    /// under a sheet or a text box nothing is taken.
    #[test]
    fn with_alt_a_sheet_or_box_keeps_the_frame() {
        let app = window(3);
        let steps = steps_of(&app);
        let mut b = SideButtons::default();
        app.set_culling(true);
        alt(&mut b, &app, ModifiersState::ALT);
        app.set_keys_open(true);
        assert_eq!(side(&mut b, &app, true), (false, false), "a sheet");
        app.set_keys_open(false);
        app.global::<crate::Typing>().set_boxes(1);
        assert_eq!(side(&mut b, &app, true), (false, false), "a text box");
        app.global::<crate::Typing>().set_boxes(0);
        assert!(steps.borrow().is_empty());
        assert_eq!(side(&mut b, &app, true), (true, true));
        assert_eq!(*steps.borrow(), [(-1, false)]);
    }

    /// The middle of the picture's area.
    fn picture(app: &App) -> (f32, f32) {
        let (at, size) = crate::testing::by_id(app, "Viewport::ta");
        (at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    /// A key held or let go, as the window hears it.
    fn key(app: &App, key: Key, down: bool) {
        let text = key.into();
        app.window().dispatch_event(if down {
            slint::platform::WindowEvent::KeyPressed { text }
        } else {
            slint::platform::WindowEvent::KeyReleased { text }
        });
    }

    /// The wheel at `at`, with `held` down for it.
    fn wheel(app: &App, at: (f32, f32), dx: f32, dy: f32, held: &[Key]) {
        for k in held {
            key(app, *k, true);
        }
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(at.0, at.1),
                delta_x: dx,
                delta_y: dy,
            });
        for k in held.iter().rev() {
            key(app, *k, false);
        }
    }

    /// Alt and the wheel over the picture step a frame a click in the
    /// Loupe and Compare: up the previous, down the next, Shift adding,
    /// a touchpad's small deltas adding up to a click, and a Mac's
    /// sideways Shift wheel stepping as the wheel.
    #[test]
    fn alt_and_the_wheel_step_in_the_loupe_and_compare() {
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let steps = steps_of(&app);
        app.set_culling(true);
        app.set_grid_open(false);
        assert_eq!(app.get_library_view(), "loupe");
        let at = picture(&app);
        wheel(&app, at, 0.0, 60.0, &[Key::Alt]);
        wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
        wheel(&app, at, 0.0, -60.0, &[Key::Alt, Key::Shift]);
        assert_eq!(*steps.borrow(), [(-1, false), (1, false), (1, true)]);
        steps.borrow_mut().clear();
        // A Mac's Shift turns the wheel sideways.
        wheel(&app, at, 60.0, 0.0, &[Key::Alt, Key::Shift]);
        // Small deltas add up to one click, and a turn starts over.
        for _ in 0..3 {
            wheel(&app, at, 0.0, -15.0, &[Key::Alt]);
        }
        wheel(&app, at, 0.0, 15.0, &[Key::Alt]);
        assert_eq!(*steps.borrow(), [(-1, true)], "not a click yet");
        for _ in 0..4 {
            wheel(&app, at, 0.0, 15.0, &[Key::Alt]);
        }
        // Two clicks in one event step one frame.
        wheel(&app, at, 0.0, -120.0, &[Key::Alt]);
        assert_eq!(*steps.borrow(), [(-1, true), (-1, false), (1, false)]);
        steps.borrow_mut().clear();
        app.set_compare(2);
        assert_eq!(app.get_library_view(), "compare");
        let at = picture(&app);
        wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
        wheel(&app, at, 0.0, 60.0, &[Key::Alt, Key::Shift]);
        assert_eq!(*steps.borrow(), [(1, false), (-1, true)], "Compare");
    }

    /// The wheel without Alt, with Ctrl, or with Shift alone steps no
    /// frame in the Loupe, and Alt and the wheel step none in Develop,
    /// under a sheet, or with the pointer off the picture.
    #[test]
    fn the_wheel_without_alt_or_off_the_picture_steps_nothing() {
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let steps = steps_of(&app);
        app.set_culling(true);
        app.set_grid_open(false);
        let zooms = Rc::new(RefCell::new(0));
        let seen = zooms.clone();
        app.on_zoom(move |_, _, _| *seen.borrow_mut() += 1);
        let at = picture(&app);
        wheel(&app, at, 0.0, -60.0, &[]);
        wheel(&app, at, 0.0, -60.0, &[Key::Control]);
        assert_eq!(*zooms.borrow(), 2, "the wheel and Ctrl zoom as before");
        wheel(&app, at, 0.0, -60.0, &[Key::Shift]);
        assert!(steps.borrow().is_empty(), "no Alt");
        // Off the picture: over the filmstrip.
        let strip = crate::testing::strip_cell(&app, 1);
        wheel(&app, strip, 0.0, -60.0, &[Key::Alt]);
        assert!(steps.borrow().is_empty(), "the filmstrip");
        app.set_keys_open(true);
        wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
        app.set_keys_open(false);
        assert!(steps.borrow().is_empty(), "a sheet");
        app.set_culling(false);
        assert_eq!(app.get_workspace(), "develop");
        let at = picture(&app);
        wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
        assert!(steps.borrow().is_empty(), "Develop");
        // The Loupe again, as a check that the wheel reaches it.
        app.set_culling(true);
        wheel(&app, picture(&app), 0.0, -60.0, &[Key::Alt]);
        assert_eq!(*steps.borrow(), [(1, false)]);
    }

    /// Alt held for the wheel is no tap of Alt: a hidden drawn menu
    /// bar does not peek at its release.
    #[test]
    fn alt_and_the_wheel_leave_the_menu_bar_hidden() {
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let steps = steps_of(&app);
        app.set_menu_bar_hideable(true);
        app.set_menu_bar_shown(false);
        app.set_culling(true);
        app.set_grid_open(false);
        let at = picture(&app);
        wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
        assert_eq!(*steps.borrow(), [(1, false)]);
        assert!(!app.get_menu_peek());
        // The window's own wheel event, which Slint has not yet seen,
        // cancels the tap too.
        let mut b = SideButtons::default();
        key(&app, Key::Alt, true);
        b.event(
            &app,
            &WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta: slint::winit_030::winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
                phase: slint::winit_030::winit::event::TouchPhase::Moved,
            },
        );
        key(&app, Key::Alt, false);
        assert!(!app.get_menu_peek());
        // The same window peeks at a clean tap.
        press(&app, Key::Alt);
        assert!(app.get_menu_peek());
    }

    /// What is left of a click is forgotten after a pause, and when
    /// the view changes, so a later nudge steps nothing.
    #[test]
    fn a_part_of_a_click_left_over_is_forgotten() {
        use i_slint_backend_testing::mock_elapsed_time;
        use std::time::Duration;
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let steps = steps_of(&app);
        app.set_culling(true);
        app.set_grid_open(false);
        let at = picture(&app);
        mock_elapsed_time(Duration::from_secs(1));
        wheel(&app, at, 0.0, -45.0, &[Key::Alt]);
        mock_elapsed_time(Duration::from_millis(400));
        wheel(&app, at, 0.0, -15.0, &[Key::Alt]);
        assert!(steps.borrow().is_empty(), "after a pause");
        mock_elapsed_time(Duration::from_millis(100));
        wheel(&app, at, 0.0, -45.0, &[Key::Alt]);
        assert_eq!(*steps.borrow(), [(1, false)], "within the pause");
        steps.borrow_mut().clear();
        // Out of the Loupe and back, with no time passing.
        wheel(&app, at, 0.0, -45.0, &[Key::Alt]);
        app.set_grid_open(true);
        slint::platform::update_timers_and_animations();
        app.set_grid_open(false);
        slint::platform::update_timers_and_animations();
        wheel(&app, at, 0.0, -15.0, &[Key::Alt]);
        assert!(steps.borrow().is_empty(), "after a change of view");
    }

    /// While the picture is dragged, with the left button or the
    /// middle, Alt and the wheel step nothing.
    #[test]
    fn alt_and_the_wheel_step_nothing_under_a_drag() {
        use slint::platform::{PointerEventButton as B, WindowEvent as E};
        let app = window(5);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(5));
        let steps = steps_of(&app);
        app.set_culling(true);
        app.set_grid_open(false);
        let at = picture(&app);
        let position = slint::LogicalPosition::new(at.0, at.1);
        for button in [B::Left, B::Middle] {
            app.window()
                .dispatch_event(E::PointerPressed { position, button });
            wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
            app.window()
                .dispatch_event(E::PointerReleased { position, button });
            assert!(steps.borrow().is_empty(), "{button:?} held");
        }
        wheel(&app, at, 0.0, -60.0, &[Key::Alt]);
        assert_eq!(*steps.borrow(), [(1, false)]);
    }
}
