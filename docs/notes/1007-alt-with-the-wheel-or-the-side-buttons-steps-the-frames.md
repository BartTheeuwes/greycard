# §1007. Alt with the wheel or the side buttons steps the frames

§1001 made the side buttons go back and forward everywhere by
default, and kept §685's frame step in the Loupe and Compare behind a
setting. People who cull with the mouse then had to choose one or the
other. Now Alt gives the step without the setting: Alt with the wheel
over the picture, or Alt with a side button anywhere, steps to the
previous or next frame in the Loupe and Compare. Alt+Shift adds the
frame to the selection. The setting, its default, and the side
buttons without Alt are unchanged.

## Where it applies

It applies only where the setting's Previous or next frame applies:
a frame open in Library's Loupe or Compare, with no grid or lightbox
over it (`frame-steps-here` in `app.slint`, which `side-button` now
reads as well). Develop is left out on purpose, as it is for the
setting. Alt with the wheel zooms there as the wheel does, and Alt
with a side button goes back or forward. The grid and the lightbox
are also unchanged.

Both inputs call `step`, the callback the arrow keys use, so the clamp
at the ends, Shift's adding, the frame kept in Compare, history, and
prefetch work the same as for an arrow. Both are held back by
`can-visit` under a sheet, a menu, a text field, a slider that has the
keys, or a drag, like the side buttons.

## The wheel

The step is in the viewport's own `scroll-event`, so it fires only
with the pointer over the picture area. Over a panel, a slider, a
list, or the filmstrip, the wheel keeps its own meaning. In the
handler, the step comes after Ctrl's zoom and after a brush's or a
patch's sizing, so Ctrl+Alt still zooms, and a tool in hand keeps the
wheel. Neither the tools nor the masks' handle wheel are reachable in
the Loupe or Compare today; the order only guards a later change.

One wheel click is one frame: the deltas add up to 60 px, Slint's
line, as the brush's sizing adds them. So a high-resolution wheel or
a touchpad steps after a click's worth of movement, and a change of
direction starts the count over. What is left of a click is forgotten after
300 ms without an Alt wheel event, and when the view changes, so a
late nudge does not step at once. While the picture is dragged with
the left or the middle button, which `can-visit` does not see, the
wheel steps nothing. One event steps one frame at most,
and any whole clicks past the first are dropped. A larger step would
skip frames, so Shift could not add them, and a fast flick on a
touchpad would run through a folder. Up is the previous frame and
down the next, the direction a list scrolls, and natural scrolling is
not turned back as a slider's value is: frames are content, as the
filmstrip's are. With Shift a Mac sends the wheel sideways, so then
the larger of the two deltas counts, as for the brush's feather.

## The side buttons

`panel::side_buttons` now records Alt with Shift from winit's
modifiers and passes it to `side-button`. With Alt held in the Loupe
or Compare, a press steps whatever the setting says. Without Alt
nothing changes. §685 already let Alt with a side button step when
the setting was on Frame, so the new case is Alt with the default.

## Alt and the menu bar

On Linux the drawn menu bar peeks at a clean tap of Alt (§993). A
wheel with Alt held is not a tap. `alt-step` cancels the tap, and so
does the window's hook on any wheel event, so releasing Alt after Alt
and the wheel leaves the bar hidden. A side button's press already
cancelled it.

On Windows the menu bar is native. winit passes Alt's release to
`DefWindowProc` when the window has a menu, and Windows opens the
menu on a release with no key between. Whether a wheel or a side
button between press and release stops that was not tried: no Windows
machine was at hand. If it does not, the fix is to send an unassigned
key with Alt held after the step, the way AutoHotkey masks the menu.
That needs a Windows test first. macOS has no Alt-tap menu.

## Desktops that take Alt and the wheel

Some window managers use Alt with the mouse themselves, and the
window never sees those events. Xfce's xfwm4 zooms the desktop with
Alt and the wheel when compositing is on. Several others move windows
with Alt and a drag but leave the wheel alone. GNOME and KDE Plasma 6
use Super for this by default. None of these was
tried here; they are the desktops' documented defaults. On those desktops the side buttons
with Alt, and the arrow keys, still step the frames. macOS binds
nothing to Option and the wheel by default.

## Keys sheet

The pointer's lines on the Keys sheet (Moving around) gain Alt+wheel
and Alt+side buttons, with the same words. `shown_words` translates
"wheel" and "side buttons" after the chord, as it already did for
"click".

## Testing

The tests use the testing backend's events and winit events passed
straight to `SideButtons::event`. No real mouse was used.

- Alt with a side button steps in the Loupe and Compare with the
  setting on its default, and Alt+Shift adds. Without Alt, or with
  Shift alone, the buttons go back and forward. In Develop, the grid,
  and the lightbox, Alt changes nothing. A sheet or a text box holds
  the step.
- Alt and the wheel over the picture step in the Loupe and Compare:
  up for the previous frame, down for the next. Shift adds, Shift's
  sideways delta counts, small deltas add up, a turn starts over, and
  two clicks in one event step once. A part of a click is forgotten after a
  pause and after a change of view, and nothing steps under a left
  or middle drag. The wheel and Ctrl with the wheel still zoom.
- The wheel alone, Ctrl with the wheel, and Shift with the wheel step
  nothing. Neither does Alt with the wheel over the filmstrip, under a
  sheet, or in Develop.
- Alt with the wheel, whether through Slint or the window's hook,
  leaves the drawn menu bar hidden, and a clean tap still shows it.
