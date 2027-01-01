# §1145. A menu item gives up a shortcut the window reads as another's (2026-12-30)

*2026-12-27*

The menu takes its shortcuts ahead of the window's key handler, so an
item that shows a chord also gets it. It gave one up only when its own
action was unmoved and another had been moved onto the chord. Three
cases slipped through, each running something other than what the key
table says:

- Two actions moved onto one chord. The window gives it to the higher
  one in the table; the other's item still held it.
- A moved Shift form. With previous frame on Ctrl+I, Ctrl+Shift+I is
  that step with Shift, but Import's item kept it.
- A fixed key. The filter's Ctrl+F and the panes' F keys were never
  checked.

The item now asks the question the window asks (`Keymap::resolve`, as
in the Loupe) and gives the chord up if the answer is another's. One
that nobody reads stays with the item. It asks as in the Loupe in every
view. In the grid a moved frame step has its arrows back, so there an
item can lack a shortcut that the window still runs for it.
