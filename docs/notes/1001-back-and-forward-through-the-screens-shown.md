# §1001. Back and forward through the screens shown

Back and forward used to go through the folders visited (§594, §620).
Alt+Left and Alt+Right worked only in the grid (§624), and a mouse's
side buttons stepped frames in the Loupe instead (§685). This change
makes back and forward go through every screen shown, using the same
stacks, and adds two buttons for them at the left end of the top bar.

## What a stop is

A stop is a screen: a place (§594), a module, and the module's view.
Library has four views: the grid, the Loupe, Compare, and the
lightbox. Develop has none. A change to any of the three adds a new
stop. Nothing else does, so a tool, a panel tab, another frame, the
selection, a filter, the sort order, a sheet, a menu, or an edit adds
no stop.

The lightbox counts as a view because Library's view switch offers it
alongside the other three. Moving between frames inside the lightbox
makes no stop.

## A literal history

Stops are kept in the order they were shown. A screen you return to
by hand is recorded again, as a browser records a page visited twice.

I considered three rules that would keep fewer stops:

- treat a return to the previous screen as a step back,
- keep each screen only once,
- drop a sequence that repeats the one before it.

Each one makes the loop between the grid and Develop take fewer
presses. Each one also makes back behave differently from a browser
in some case. The first fails the simplest case: after going from
Develop back to the grid, back no longer returns to Develop. So this
starts with the literal history and no rule on top of it. The cost
is that culling twenty frames by going between the grid and Develop
leaves forty stops. The stacks hold five hundred stops each (`KEPT`).

## How the screen is read

The `screen` property in `app.slint` is computed from the flags that
already decide the module and the view (`workspace`, `library-view`,
`lightbox`). Code that opens a screen does not tell the history about
it, so a new way to reach a screen is recorded without extra work, as
§594 does for places. Not every way to a module goes through
`workspace-asked` (D sets the flags directly), which is why the
history reads the result instead of hooking the call.

One action can change several flags, and opening a folder from the
Loupe changes the place as well. Slint runs a `changed` handler once,
after the current event, so `changed screen` calls `screen-changed`
only after every flag has its new value. When a list lands, Rust
bumps `screen-tick` (`visited::heard`), which calls the same
callback. `Visited::landed` records the stop for the place being left
when the new place lands, because the frame it was left on is only
known then. It then marks the screen as unread, and the next read
takes the current screen without recording a second stop.

## Screens shown while a list is loading

While a folder is being read, the window may show a screen on the
way to it that the user never chose. `roots::open_listing` and
`send_view` tell the history that a read was sent
(`Visited::reading`), and the screen is not read again until the list
lands (`Visited::landed`) or the read ends without landing (empty
folder, read failure, or give-up via `Visited::read_ended`). Stepping
within the currently open place cancels any in-flight read so a slow
listing cannot land later and override the step.

## Stepping within the place that is open

When the next stop is in the already-open place, no list changes.
`step` updates the stacks immediately and switches to the screen by
name through `show-screen`. That function switches the module with
`workspace-asked`, then the view with `library-view-to` or
`lightbox-enter`. It names the view explicitly because
`workspace-asked("library")` alone follows the Back to Library
setting. §594 dropped any stop matching the open place because
`check` reported it as gone, whereas it is now a valid stop.

## Stepping to another place

The place is opened first, through §594's path, which checks the
disk and handles a folder that is gone or not responding. The stop's
screen is queued (`ScreenSync::ApplyAfterLand`) and shown when the list lands.

## The export queue

The export queue's view lists the frames waiting to export in
Library's grid. It is not a place (§594), so the open place stays the
one before it. It is not a screen either, because its grid and Loupe
are Library's. Opening it therefore makes a stop only when it changes
the view, and that stop belongs to the place before it.

A step from the queue to a stop in that place has to leave the queue
first. `show-screen` does this with `workspace-asked`, the same way
the module strip leaves it. That reads the place's list again, and
the stop's view is shown when the list lands. Forward from there goes
to the place's screen and never back into the queue.

## Which frame is shown

A stop keeps the frame it was left on (§620). That frame is shown
only when the step changes the list. A step that changes no list
leaves the current frame on screen, as the module strip does. For
example, back from Develop to the grid lands on the frame that was
open in Develop.

## What Compare was showing

A stop in Compare keeps what it was comparing (`Compared`): the
chosen frames, a file's versions, or a stack. Going back to a
versions comparison selects the file and calls `versions::compare`,
the same function the frame menu uses. A stack comparison calls
`stacks::compare`. A comparison of chosen frames is rebuilt from the
current selection. Both compare functions call `heard`, so a change
made while already in Compare is recorded.

## Restoring a stop

Whatever a stop keeps is restored by the function a user's action
would call, and that function decides what to do when the thing is
gone. A frame no longer in the list falls back as §620 describes, and
a file with no versions left says so and compares nothing. The
history does no checks of its own. A stop holds a path or an id,
never a row index.

After a step, the history reads the screen and accepts whatever is
shown. If the step ends on the same screen it started from (the Loupe
of a folder that has since been emptied shows the grid), the stop
pushed for the screen being left is removed, so the current screen
never appears in its own back stack.

## Checking places that share a folder

A press checks up to sixteen folders on disk (§594). With many stops
in one folder, the stops of a folder that is gone could use up all
sixteen checks. A stop in the same place as an earlier candidate
reuses that candidate's result (`Check::As`).

## Keys and buttons

Alt+Left and Alt+Right moved from the grid's key handler to `on-chord`,
after Original-preview reset and active-drag handling, so they work in
every module. All entry points (keyboard shortcuts, mouse side buttons,
and the grid's pointer handler) share `can-visit()` so none fire under a
sheet, menu, text field, focused slider, or active drag. A held key
steps once. The key ids are still `visit-back` and `visit-forward`, so a
binding changed in Settings is kept and reflected in the top bar hover
cards and the setting tooltip.

The top bar has two `StripIcon`s at its left, the first above the
module strip's column. `StripCard` gains a `start` property that
opens the hover card from the icon's left edge so it stays inside the
window. Each button is dimmed when there is nowhere to go
(`visit-back-on`, `visit-forward-on`). If a press finds every place
gone or not responding, the status line says so, since the button was
enabled.

The View menu has Back and Forward as its first two items. Each calls
`on-chord` with its default chord, as the menu bar's other key-backed
items do, and is dimmed with its top bar button. `keys::menu_chord_keys`
maps chord names that differ from Slint's key names (`LeftArrow`,
`RightArrow`, `UpArrow`, `DownArrow`, `Escape`), so the menu shows the
active binding.

## Mouse side buttons

Today the side buttons step frames in the Loupe (§685) and go through
the folders visited in the grid (§594). A button that does different
things in different views is confusing, and browsers and file
managers use the back button to go back everywhere. So by default the
side buttons now go back and forward in every module and view, as
Alt+Left and Alt+Right do. This changes §685's default.

People who cull with a thumb on the side buttons rely on §685's step,
so it stays as a choice. Settings has a new row, Mouse side buttons
in Loupe and Compare views, on the Keys page under Moving around, below
the keys for back and forward. It is stored as `side_buttons` in
settings.json, next to `keys` rather than inside it, because it is
not a key chord. Reset to defaults resets it along with the key
bindings.

- **Go back or forward** is the default. The buttons go back and
  forward in the Loupe and Compare as everywhere else.
- **Previous or next frame** keeps §685's step in the Loupe and
  Compare, and Shift extends the selection. In Develop, the grid, and
  the lightbox the buttons still go back and forward, so the setting
  changes the two views where a frame is open in Library and nothing
  else.

The window's own event hook (`panel::side_buttons`) takes every press
and asks `side-button`, so no view leaves a press for a surface under
the pointer to handle or drop.

Both options keep the existing guards: nothing happens under a sheet,
a menu, a text field, or a slider that has the keys.

This is a setting rather than a rebindable action (§390) for three
reasons. The Keys page binds key chords and listens for a key press,
not a mouse button. The frame step is a fixed line of the keys table
with no action to bind to. And Previous or next frame does different
things in different views, which one binding cannot express.

## Not done

- A stop keeps its frame as a file, so a step to another folder lands
  on the file, not on the version of it that was open.
- A window with no place open (files from several folders opened from
  the desktop) records no stops until a folder or collection is
  opened.
- The export queue as a stop of its own.
- A list of the earlier stops from a right-click on the back button.
- Any rule that shortens a loop. If the literal history turns out to
  be tedious when going between the grid and Develop, the three rules
  above are the candidates.

## Testing

The tests use the testing backend's events. No real mouse or window
was used.

The tests cover:

- a module change and a view change each make a stop, and a frame
  change does not
- a step within the open place reads no list and keeps the frame
- a step to another place shows its screen when the list lands, on
  the frame it was left on
- a screen shown while a list is loading makes no stop
- back from the export queue leaves it for the place's screen, and
  forward does not go back into it
- the lightbox is a view
- a step that ends on the same screen is undone
- stops in one place share one disk check
- back to a versions comparison compares them again
- the top bar's buttons dim and work
- by default the side buttons go back and forward in every view and
  step no frame, and with Previous or next frame they step the frame
  in the Loupe and Compare only
- Alt+Left and Alt+Right work in Develop, the grid, and the lightbox,
  step once for a held key, and do nothing under a sheet or in a
  text field
