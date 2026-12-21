# §1002. Picture only: the bars hide with Tab, and every hidden part leaves a handle

On a 14 inch laptop or a 1080p screen, the top bar and the two side
strips take room from the picture that the panels already share. Tab
already put the top bar and the strips away with the panels and the
filmstrip, but the bars left no handle. The only ways back were Tab
or the lightbox. A common setup could not be reached at all: the right
panel with the sliders open, and nothing else.

## What changed

- **F5** hides or shows the top bar. **F9** hides or shows both side
  strips. F9 follows Tab's rule over the two: with either strip
  showing it hides both, and with neither showing it shows both.
  Both keys can be rebound in Settings, like most actions. Tab and F6
  to F8 stay fixed.
- **Tab** hides six parts: both panels, the filmstrip, the top bar and
  both strips. Tab again brings back what it hid. Its memory follows
  §633: a part shown or hidden by hand (F5 to F9, a handle, the View
  menu) leaves the memory, so Tab never undoes a choice made by hand.
- **Panels hidden by hand** with F6, F7 and F8 leave the bars showing.
  Tab after that hides the bars, and Tab again brings back only the
  bars, since the panels were hidden by hand.
- **Handles.** Every edge with something hidden shows one 14 px
  handle, and a click shows everything hidden on that edge. One handle
  for each edge, not one for each part: an edge with a strip and a
  panel hidden would otherwise need two handles side by side, 28 px of
  targets to tell apart. Its hover text names what it brings back:
  Show panel, Show modules, Show tools, Show top bar, or Show
  filmstrip.
- **The View menu** gains Hide panels and bars (does what Tab does,
  checked while all six parts are hidden), Top bar, and Side strips. The panel items are reordered
  to follow their keys, and the six items show their shortcuts (Tab
  and F5 through F9). `menu_chord_keys` now allows bare `Tab` and
  function keys (`F1`–`F24`) alongside modifier chords; they are
  cleared when a text input or sheet has focus (`menu-live`), and
  cleared while disabled in the lightbox so `Tab` still toggles the
  left panel there. A Mac shows none of these bare keys in the menu.
  Its system menu takes the key before the window hears it, so a held
  key would run the item on every repeat. The keys still work there
  through the window. Held, Tab and F5 to F9 toggle once, as F11
  already did. The menu asks `menu_repeat`, which now also follows a
  bare key while the window hears it held.
- **The lightbox** is unchanged. It still hides the bars with no
  handles, and F5, F9 and the three new View items are disabled in it.
- **Running jobs** show as a 60 × 3 px bar at the right end of the top
  handle while the top bar is hidden. It fills to the share done,
  slides when the share is not known, and is red after a job failed
  with nothing else running. When the work is done it draws nothing.
  It is not a button: a click on the handle shows the top bar, and
  with it the jobs list.
- **The lost-GPU banner** moves out of the top bar into a row at the
  top of the picture view, so it still shows with the top bar hidden
  and never reaches over the panels. The row is a `Banner` component
  in `kit/`, so a later banner is one more child of the row.
- **Saved.** What is hidden, and what Tab will bring back, are saved
  for each workspace across restarts. This departs from §633, which
  kept Tab's memory for the session only. With the bars in it, a
  restart that forgot it would leave Tab with nothing to bring back
  but everything, and the setup made by hand would be lost.

## What was set aside

- **Panels that open narrower, or closed, below a window width.**
  Every 14 inch laptop and 1080p screen would have opened with a
  panel closed. The panels open as before on every screen.
- **A second key (Shift+Tab) for picture only.** Tab already hid
  everything, so a second key would have done nearly the same thing.
- **A key that cycles through layouts.** Each press would need a
  message to say where it landed, and the part wanted is never more
  than one key away with F5 to F9.
- **Showing a hidden part on hover.** The handles sit beside the
  scrollbar, the system menu bar and the taskbar, so the pointer
  crosses them on its way somewhere else. Other photo editors that do
  this are often switched to click only. It can come later as a
  setting.
- **A corner ring or a full-width bar for jobs.** Every corner of the view
  already holds something in some view, and a bar across the whole
  handle was too much movement beside the picture.

## Code

- `panes.rs` holds the rule over the six parts. The window calls it
  with the parts in scope: all six outside the lightbox, the panels
  alone in it.
- A workspace's layout is one struct in `app.slint` and `panes.rs`
  rather than a property for each workspace and part, so adding the
  bars did not triple the properties again.
- `Meter` in `kit/meter.slint` draws every thin progress bar: the
  viewport's, the jobs list's and a job card's, and now the jobs bar
  in the top handle.
- `Banner` in `kit/banner.slint` (40 px, `Theme.banner`) holds notice
  rows over the picture. Its buttons use `PanelButton`'s `outlined`
  style with a `border-on-tint` theme token so they stay legible over
  tinted backgrounds.
- `EdgeStrip` takes the edge it sits on, so the top and right handles
  share the left and bottom handles' drawing.

**Tested.** In `panes.rs`, the Tab rule over every pairing of the six
parts' state with Tab's memory. In the window: F5 and F9 hide and show
their bars and handles, the jobs bar shows while work runs or has
failed and not after, Tab hides all six and leaves handles, Tab again
restores what was showing, F5 or F9 between two Tabs is not undone,
F6 to F8 manually leave the bars, the lightbox hides the bars with no
handles, a workspace's layout and Tab's memory survive a restart, and
the lost-GPU banner's tests run against its new place. Manually
verified in a release build on Windows. The handles' hover text and the
slide of a jobs bar whose share is not known have no automated test.
