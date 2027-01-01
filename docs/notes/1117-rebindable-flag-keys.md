# §1117. Pick, reject, and unflag keys that can be changed (2026-12-28)

*2026-12-27*

Issue 380: rate with one hand while the other moves through frames.
Pick, reject, and unflag are three actions in the keys table (§390),
with P, X, and U as their defaults. Ratings and labels stay fixed.

**Shift forms.** Shift with a flag's key flags too, as before, and
follows the key as the step's Shift form does, so a flag moved to L
takes Shift+L from the canvas, and both rows say so. Unlike the step, a
flag is not the Loupe's alone: the grid and the lightbox give the same
answer as the Loupe, and only the step's form is taken there ahead of
an action. Where two forms land on one chord, the moved action's wins.

**What the handler sends.** It passed the press's own text on to
`meta-key`. It now passes the chord, since a flag's key may be any: a
rating's or a label's chord is its text already, and a flag's is P, X,
or U, with `Shift+` on it when that was held, which the browser takes
off.

**A key already taken.** Someone who had put an action on P, X, or U
keeps it, and the flag then has only its Shift form; with an action on
Shift+P, Shift+X, or Shift+U, the flag keeps only its plain key. Neither
sees a change, since an action moved onto a chord still wins over one
holding it by default, and both rows say so in red.

**The menu bar** shows a flag's chord when it is one a menu can show
(with Ctrl or Alt, or, except on a Mac, a function key), as for Undo or
Open. A bare letter is not shown, as before.
