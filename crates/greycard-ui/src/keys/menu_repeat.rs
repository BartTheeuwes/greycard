//! Whether a menu item's chord is a held key's repeat. The menu takes
//! its chords before the window's key handler, and a held key runs the
//! item again on each repeat, so `menu-chord` asks here. On a Mac and
//! Windows the system matches the chord and the window never hears its
//! press, so the press is not where to look. The chord is a repeat when
//! the same chord ran last and nothing was let go since: no key other
//! than a modifier, and not every modifier.

use std::cell::{Cell, RefCell};

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, NamedKey};

thread_local! {
    /// The chord the menu ran last, while nothing has been let go.
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Whether Ctrl, Alt, or Cmd (Super) is held, as the window last
    /// heard.
    static HELD: Cell<bool> = const { Cell::new(false) };
}

/// The menu ran `chord`: whether that is a repeat of the run before.
/// A run with no modifier held (a click) is never one, nor followed
/// by one.
pub(crate) fn ran(chord: &str) -> bool {
    let repeat = LAST.with(|l| l.borrow().as_deref() == Some(chord));
    let next = HELD.get().then(|| chord.to_string());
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
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
            key_released(is_modifier(&event.logical_key));
        }
        WindowEvent::Focused(false) => {
            modifiers(false);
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

fn key_released(modifier: bool) {
    if !modifier {
        forget();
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
    fn clicks_with_no_modifier_never_repeat() {
        fresh();
        assert!(!ran("F6"));
        assert!(!ran("F6"));
    }
}
