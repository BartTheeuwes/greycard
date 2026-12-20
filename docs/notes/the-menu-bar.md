# Cross-platform menu bar

Issue 647 requested a macOS menu bar with export and "Edit in" actions and
macOS Help menu search. This adds a menu bar across all three platforms via
Slint's `MenuBar`: native via `muda` on macOS and Windows, and drawn inside the
window on Linux.

## Menus

Five top-level menus following Lightroom's split:

- **File:** Open folder, Recently opened, Import from a card or folder, Import
  a Lightroom catalog, Export, Export with the last settings, Edit in, Reveal
  in file manager, Go to folder, Quit.
- **Edit:** Undo, Redo, Select all, Previous/Next frame, Add to collection,
  Stack, New version, New version from the original, Delete, Back up to, Move
  rejected frames, Remove from queue, Settings.
- **Frame:** Rating, Flag, Label, Advance after rating, Shift capture time,
  Turn left/right, Copy/Paste/Sync settings, Reset to Original, Clear history,
  Black and white, New mask, Merge.
- **View:** Library, Develop, Grid, Loupe, Compare, Lightbox, Compare versions,
  Filter, Tools, Left panel, Right panel, Filmstrip, Full screen, Menu bar
  (Linux/drawn bar only), Original, Side by side, Soft proof, Clipping
  warnings, Show mask, Jobs.
- **Help:** Keys, User guide, Report a problem, Check for updates, About
  greycard.

Every item invokes an existing window action. Top-level menu titles and the
Stack submenu use the `"menu"` gettext context so they do not collide with tab
or noun translations. Settings, Quit, and About carry
their `MenuItemRole` values so macOS moves them into the application menu.
About greycard and Check for updates open Settings to the About tab, and the
latter triggers an immediate update check.

## Shared key dispatch

The window key handler's body moved into
`keys.on-chord(chord, text, repeat, shift)`. Shortcut-backed menu items call it
with their default chord (which `keys.rs` resolves for user rebindings), so
per-view rules (such as `S` toggling stacks in Grid and soft proof in Loupe)
and modal sheet guards stay identical across keyboard and menu activation.
Items without shortcuts route through `menu-pick` to the existing callbacks.

## Modifier chords only

`MenuItem.shortcut` both displays a shortcut and intercepts the key before the
window receives it (via native menus on macOS/Windows and
`process_menubar_shortcuts` in `i-slint-core` on Linux). Binding bare single
keys would swallow typing in text inputs and drop key-release events for held
keys (`Space`, `\`).

Only chords with `Ctrl` (`Cmd` on macOS), `Alt`, or `Meta` are bound via
`keys::menu_keys`. Bare single keys stay in the window key handler and are
listed in the Keys sheet. Shortcuts clear whenever the window `FocusScope`
loses focus (unless a drawn menu popup holds it), so text inputs, slider
fields, and the Settings shortcut recorder keep `Cmd+C`, `Cmd+V`, and recorded
chords. `menu-live` is a plain property updated imperatively (in `changed
menu-up` and `keys`'s `init` / `changed has-focus`) rather than a binding,
because dirtying a binding while a drawn menu is open causes Slint to renumber
the menu entries and drop clicks on the open popup. If another action is rebound onto a chord, the menu yields to that
action. Rebinding bumps `keys-rev` to refresh all menu shortcuts.

## Disabled states and checkmarks

Inapplicable items are disabled rather than hidden so positions stay stable and
searchable. (The right-click context menu still hides inapplicable items to
stay compact.)

| Condition | Disabled items |
|---|---|
| Modal sheet open | Everything except Quit and Help links (Keys opens a sheet, so it is also disabled) |
| No photo open | Photo menu, plus File/Edit/View items that require a photo |
| Text input focused | Undo, Redo, Select all, Copy settings, Paste settings |
| Single photo selected | Stack selected photos, Merge, Sync settings |
| Collection open | Stack selected photos |
| Photo not in a stack | Expand stack, Set as top, Remove from stack, Compare stack |
| Grid open | Soft proof, Clipping warnings |
| Outside Develop | Black and white, New mask, Develop tools, Original, Side by side, Show mask |
| Cropping | New mask |
| In export queue | Editing actions. Remove from queue is enabled only here |
| Nothing to act on | Paste settings, Clear history, Move rejected photos, Jobs, Go to folder, Compare versions |
| Empty dynamic list | Recently opened, Back up to, Edit in |
| Import running | Import from a card or folder |

Panels, overlays, tools, Full screen, and Menu bar use checkmarks on fixed
titles instead of toggling Show/Hide labels. Because Slint's `MenuItem::activate`
sets `checked` directly (which breaks one-way bindings) and `changed` handlers
inside `MenuItem` do not run in Slint 1.19, each checkable item binds two-way
(`checked <=> root.check-*`) to a root property kept in sync by root `changed`
handlers and reconciled at the end of `activated`. Workspaces and views omit checkmarks because
native checkable items flip their own checkmark on click, which desyncs when
clicking the already-active view.

Menu shortcuts fire on every key-repeat event in Slint without passing a repeat
flag. `keys/menu_repeat.rs` tracks whether the same menu chord fired without an
intervening key release (fed by `side_buttons.rs`), so `if (!repeat)` guards in
`keys.on-chord` still hold for held menu chords on all platforms.

`Stack selected photos` (`Ctrl+G`) and `Unstack` (`Ctrl+Shift+G`) rely only on
live window state rather than debounced selection facts, since a disabled menu
item can swallow its shortcut. Stack requires more than one selected photo
outside a collection. Unstack stays enabled whenever an editable photo is open
(no-op if not stacked, matching the key).

## Per-selection state and right-click targeting

Selection-dependent properties (stacks, versions, history, Go to folder,
archives, Edit in apps) are populated by `panel::menu::show_bar_facts` and
shared with the context menu (`show_facts` adds context-menu-only properties).

The menu bar refreshes via `bar-facts-asked` 150 ms after the latest selection,
workspace, selection-count, freeze, or undo change, handled key press,
menu-bar action, left-button release (for panel-button clicks that mutate state
without changing selection), or context menu dismissal. Refreshes are skipped
while a context menu or modal sheet is open, since sheets opened from a context
menu (such as "All archives...") still read that menu's properties, and run once
the sheet closes. `bar-refresh()` explicitly stops and starts the timer because
Slint's `Timer::restart()` is a no-op when stopped.

Unchanged refreshes do not rebuild the native menu: Slint skips notifications
when a scalar property is set to its current value, and the Edit in and archive
lists reuse their existing models when row contents match.

Because `menu_asked` stores the right-clicked photo in `views.menu_file`, and
Reveal, Edit in, Go to folder, stacks, and versions prefer `menu_file` over
`st.current`, `menu-picked` clears `views.menu_file` via `bar-aimed` before
dispatching. (`menu_file` cannot be cleared on popup close because the popup
closes before its item callback runs.)

## Drawn menu bar and `root.height` (Linux)

When no native menu bar is present, Slint's `MenuBar` lowering
(`lower_menus.rs`) wraps window children in an element inside a layout below
the bar, turning `root.height` into that wrapper's height. Unpositioned
children caused `root.height` to follow content layout instead of window height,
making the Masks list animate from a clipped height on Linux and stay clipped
in headless tests.

Placing the window content at `(0, 0)` (`content := VerticalLayout { x: 0; y: 0; }`)
keeps `root.height` bound to the window height minus the bar. `App` declares
its own minimum size using the content minimum plus `bar-h` (assigned from the
content's `y` position rather than bound, to avoid a layout loop). Tests hide
the drawn bar (`menu-bar-drawn: false`) so coordinates match macOS and Windows
while still exercising menu shortcuts.

Where Slint draws the bar inside the window (`not(any(target_os = "macos", windows))`),
the bar is hidden by default to avoid stacking with the title bar and top bar.
Tapping `Alt` cleanly (within 500 ms, with no other key, modifier, or mouse
press) temporarily reveals it (`menu-peek`) until a menu closes, `Esc` or `Alt`
is pressed again, a click lands outside the bar, or the window loses focus.
Users can also pin the bar visible or hidden via **View > Menu bar**, `Ctrl+M`,
or **Settings > Workspace > Show the menu bar** (`menu_bar_shown` in
`settings.rs`). Menu shortcuts keep working while the bar is hidden. macOS and
Windows omit the menu item, shortcut, Alt peek, and setting.

## Follow-up work

- Items for features not yet on `master` (Map, Export module, mask shapes and
  clipboard, metadata presets, feature/camera Help forms) will land with those
  features.
- Register the macOS Help and Window menus with AppKit
  (`set_as_help_menu_for_nsapp` / `set_as_windows_menu_for_nsapp` via `objc2`
  or upstream Slint menu roles) and add a macOS-only Window menu.
- Show bare single-key shortcuts without intercepting them (needs display-only
  shortcut support or per-platform handling).
- Verify the native bar on Windows and the drawn bar on Linux on real machines.
