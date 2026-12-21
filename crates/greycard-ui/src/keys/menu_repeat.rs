//! Whether a menu item's chord is a held key's repeat. The menu takes
//! its chords before the window's key handler, and a held key runs the
//! item again on each repeat, so `menu-chord` asks here. On a Mac and
//! Windows the system matches the chord and the window never hears its
//! press, so the press is not where to look. The chord is a repeat when
//! the same chord ran last and nothing was let go since: no key other
//! than a modifier, and not every modifier. A chord with no modifier
//! (F7, Tab) is followed while a key the window heard pressed is still
//! down.

use std::cell::{Cell, RefCell};

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, NamedKey};

thread_local! {
    /// The chord the menu ran last, while nothing has been let go.
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Whether Ctrl, Alt, or Cmd (Super) is held, as the window last
    /// heard.
    static HELD: Cell<bool> = const { Cell::new(false) };
    /// Whether a key other than a modifier is down, as the window last
    /// heard.
    static DOWN: Cell<bool> = const { Cell::new(false) };
}

/// The menu ran `chord`: whether that is a repeat of the run before.
/// A run with no modifier and no key held (a click) is never one, nor
/// followed by one.
pub(crate) fn ran(chord: &str) -> bool {
    let repeat = LAST.with(|l| l.borrow().as_deref() == Some(chord));
    let next = (HELD.get() || DOWN.get()).then(|| chord.to_string());
    LAST.with(|l| *l.borrow_mut() = next);
    repeat
}

/// One of the window's events, before Slint has it.
pub(crate) fn heard(event: &WindowEvent) {
    match event {
        WindowEvent::ModifiersChanged(m) => {
            let s = m.state();
            modifiers(s.control_key() || s.alt_key() || s.super_key());
        }
        WindowEvent::KeyboardInput { event, .. } => {
            let modifier = is_modifier(&event.logical_key);
            if event.state == ElementState::Released {
                key_released(modifier);
            } else if !modifier {
                key_pressed(event.repeat);
            }
        }
        WindowEvent::Focused(false) => {
            modifiers(false);
            DOWN.set(false);
        }
        _ => {}
    }
}

fn modifiers(held: bool) {
    HELD.set(held);
    if !held {
        forget();
    }
}

/// A key other than a modifier went down: a fresh press ends what ran
/// before, its repeats keep it.
pub(crate) fn key_pressed(repeat: bool) {
    if !repeat {
        forget();
    }
    DOWN.set(true);
}

pub(crate) fn key_released(modifier: bool) {
    if !modifier {
        forget();
        DOWN.set(false);
    }
}

fn forget() {
    LAST.with(|l| *l.borrow_mut() = None);
}

fn is_modifier(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() {
        modifiers(false);
        DOWN.set(false);
    }

    #[test]
    fn a_held_chord_repeats_until_its_key_is_let_go() {
        fresh();
        modifiers(true);
        assert!(!ran("Ctrl+E"));
        assert!(ran("Ctrl+E"));
        assert!(ran("Ctrl+E"));
        key_released(false);
        assert!(!ran("Ctrl+E"));
    }

    #[test]
    fn letting_go_of_the_modifiers_ends_a_repeat() {
        fresh();
        modifiers(true);
        assert!(!ran("Ctrl+M"));
        modifiers(false);
        modifiers(true);
        assert!(!ran("Ctrl+M"));
    }

    #[test]
    fn a_shift_let_go_does_not_end_a_repeat() {
        fresh();
        modifiers(true);
        assert!(!ran("Ctrl+Shift+G"));
        key_released(true);
        assert!(ran("Ctrl+Shift+G"));
    }

    #[test]
    fn another_chord_is_not_a_repeat() {
        fresh();
        modifiers(true);
        assert!(!ran("Ctrl+Z"));
        assert!(!ran("Ctrl+Y"));
    }

    #[test]
    fn a_held_key_with_no_modifier_repeats_until_let_go() {
        fresh();
        key_pressed(false);
        assert!(!ran("F7"));
        key_pressed(true);
        assert!(ran("F7"));
        assert!(ran("F7"));
        key_released(false);
        assert!(!ran("F7"));
    }

    #[test]
    fn a_fresh_press_is_not_a_repeat() {
        fresh();
        key_pressed(false);
        assert!(!ran("Tab"));
        key_pressed(false);
        assert!(!ran("Tab"));
    }

    #[test]
    fn clicks_with_no_modifier_never_repeat() {
        fresh();
        assert!(!ran("F6"));
        assert!(!ran("F6"));
    }
}
