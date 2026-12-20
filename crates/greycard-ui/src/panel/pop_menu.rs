//! The menus drawn in the window
//! (§907): `kit/menu.slint` holds
//! them, the keys included. Here is the one thing Slint leaves to Rust:
//! a pick shuts the menus before it does what it does, so a sheet it
//! opens keeps the keys (Slint gives a closing popup's keys back to
//! what had them when it opened), and shuts the menus alone, not a
//! popover a menu is in. The shut menus are kept until the event is
//! done, so the row whose pick is running, one a `for` made among
//! them, is still there to run it.

use std::cell::RefCell;

use i_slint_core::window::PopupWindowLocation;
use slint::ComponentHandle;
use slint::private_unstable_api::re_exports::{ItemTreeRc, WindowInner, WindowKind};

use crate::{App, MenuState};

thread_local! {
    /// How many popups stood under the root menu when it opened.
    static FLOOR: RefCell<Option<usize>> = const { RefCell::new(None) };
    /// The menus just shut, held to the loop's next turn.
    static KEPT: RefCell<Vec<ItemTreeRc>> = const { RefCell::new(Vec::new()) };
}

/// The window's popups but its tooltips, bottom first: their ids.
fn popups(app: &App) -> Vec<std::num::NonZeroU32> {
    WindowInner::from_pub(app.window())
        .active_popups()
        .iter()
        .filter(|p| !matches!(p.window_kind, WindowKind::ToolTip))
        .map(|p| p.popup_id)
        .collect()
}

/// A menu about to open over the popups up now. A root menu (`!sub`)
/// resets the floor so stale state from a previous Escape or outside
/// click cannot close an unrelated popover underneath; a submenu keeps
/// its parent menu's floor.
fn opening(app: &App, sub: bool) {
    let up = popups(app).len();
    FLOOR.with_borrow_mut(|floor| {
        if !sub || floor.is_none() {
            *floor = Some(up);
        }
    });
    if !sub {
        let (x, y) = popover_corner(app);
        let menus = app.global::<MenuState>();
        menus.set_under_x(x);
        menus.set_under_y(y);
    }
}

/// Returns the window origin of the topmost non-tooltip popup so a menu
/// opened from inside it can convert its popup-relative coordinates to
/// window coordinates, or `(0.0, 0.0)` when opened in the main window.
fn popover_corner(app: &App) -> (f32, f32) {
    WindowInner::from_pub(app.window())
        .active_popups()
        .iter()
        .rfind(|p| !matches!(p.window_kind, WindowKind::ToolTip))
        .map_or((0.0, 0.0), |p| match &p.location {
            PopupWindowLocation::ChildWindow(at) => (at.x, at.y),
            PopupWindowLocation::TopLevel(_) => (0.0, 0.0),
        })
}

/// The menus shut, top first, down to the popups under the first.
fn shut_now(app: &App) {
    let Some(floor) = FLOOR.with_borrow_mut(Option::take) else {
        return;
    };
    let window = WindowInner::from_pub(app.window());
    let shut: Vec<(std::num::NonZeroU32, ItemTreeRc)> = window
        .active_popups()
        .iter()
        .filter(|p| !matches!(p.window_kind, WindowKind::ToolTip))
        .skip(floor)
        .map(|p| (p.popup_id, p.component.clone()))
        .collect();
    for (id, _) in shut.iter().rev() {
        window.close_popup(*id);
    }
    KEPT.with_borrow_mut(|kept| kept.extend(shut.into_iter().map(|(_, c)| c)));
    slint::Timer::single_shot(std::time::Duration::ZERO, || {
        KEPT.with_borrow_mut(Vec::clear);
    });
}

/// The menus deeper than `depth` shut, top first: the root menu's
/// popup stands at the floor, and each submenu's on the one it opened
/// from.
fn shut_above(app: &App, depth: i32) {
    let Some(floor) = FLOOR.with_borrow(|floor| *floor) else {
        return;
    };
    let keep = floor + usize::try_from(depth + 1).unwrap_or(0);
    let shut: Vec<_> = popups(app).into_iter().skip(keep).collect();
    let window = WindowInner::from_pub(app.window());
    for id in shut.into_iter().rev() {
        window.close_popup(id);
    }
}

pub(crate) fn install(app: &App) {
    // The menu bar's items held still while a popup is up (`bar-sync`).
    let weak = app.as_weak();
    app.on_popup_up(move || {
        weak.upgrade()
            .is_some_and(|app| crate::panel::side_buttons::popups(&app) > 0)
    });
    let menus = app.global::<MenuState>();
    let weak = app.as_weak();
    menus.on_opening(move |sub| {
        if let Some(app) = weak.upgrade() {
            opening(&app, sub);
        }
    });
    let weak = app.as_weak();
    menus.on_shut_above(move |depth| {
        if let Some(app) = weak.upgrade() {
            shut_above(&app, depth);
        }
    });
    let weak = app.as_weak();
    menus.on_shut_now(move || {
        if let Some(app) = weak.upgrade() {
            shut_now(&app);
        }
    });
}

#[cfg(test)]
mod tests;
