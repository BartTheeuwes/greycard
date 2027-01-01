# §1164. The Fit sheet's list of groups grows with the window (2026-12-31)

The sheet behind **Fit this camera's look** lists a line a group, and
the list stopped at 200 px, about six lines, whatever the window's
height. A library of twenty groups was read a few lines at a time in a
sheet that had most of the window free around it. Issue 1111.

The sheet itself could already grow: it is as tall as it needs, up to
the window less a margin. Only the list inside stopped early. The list
now takes what the window has to spare: the window's height, less the
margin, the buttons, and what the sheet holds above and below the
list. The lines above the list and the lines below it are each a
layout of their own now, so the list can read their heights without
reading its own.

**A small window.** Where that comes to less than 200 px the list
is held to 200 px at most, as it was, and the sheet's body scrolls, as
it did. **Close** and **Fit** are outside the part that scrolls, under
it. Nothing about that changed; a test now holds it, down to the
smallest window the app allows.

**During a run.** A run writes a line a group under the list as each
lands. Those lines are part of what is below the list, so the list
gives up height to them, down to 200 px for a list that long, and
past that the body scrolls. A group at the list's foot can go out of
sight as the list shortens, where a list of a fixed height kept it.

Tests, in `panel::camera_match`: `the_group_list_grows_with_the_window`
(twenty groups all in the list in a window 1400 high, a shorter list
in one 700 high, the buttons in the window both times; it fails on the
old sheet) and `the_buttons_stay_in_view_and_the_last_line_in_reach`
(windows 1400, 700 and 400 high and the app's smallest, with notes
above the list that wrap, before a run and with twenty
result lines: the buttons are in the window under the body, and the
body's last line is in it or the wheel brings it in).
`the_group_list_scrolls_to_its_last_wrapped_group` now runs in a
window 500 high, where the list has nothing to spare and still
scrolls.
