# §1175. Rating and label keys that can be changed (2026-12-29)

Issue 380 again: after pick, reject, and unflag, the ratings (0 to 5)
and the labels red to blue (6 to 9) are ten actions in the keys table
(§390), a line each, with today's digits as their defaults. The two
lines "1 to 5, 0" and "6 to 9" are gone from the Keys menu.

**No Shift forms.** Shift with a digit is another character on most
boards, so these keys never had one, and a rating moved to K leaves
Shift+K free. A digit is read by its character: the number row and the
keypad are one key, and on a French board, where the digits need Shift,
the row's bare keys (&, é, ") can be given to the ratings.

**What the handler sends** stays 0 to 9: a moved key reaches `meta-key`
as its default, so nothing past the table knows of the change.

**A key already taken.** An action someone had put on a digit keeps it,
as when the digits were fixed; both rows now say so in red.

**The menu bar** shows the chord when it is one a menu can show. The
Label menu's red to blue now run the key's own path, not the frame
menu's: a menu hears a held shortcut's repeats, and each would have
turned the label on or off again. Purple and None have no key. As the
key does, red to blue also leave Original for the edit; Purple and None
do not.

The Rating menu always sets the stars it names (§1140), and the menu
hears a chord before the window. So with **Clear a rating by pressing
its key again** on, the items for 1 to 5 show no chord, and the key
goes to the window, where a second press clears. A held chord rates
once there too, or with Move on it would rate a run of frames.
