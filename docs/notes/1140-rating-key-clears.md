# §1140. A rating key that clears (2026-12-30)

Issue 1188: rating with one hand on 1 to 5, a wrong press is taken back
only with 0 or Ctrl+Z, though the label keys and a click on a star both
clear on the second press. We added a setting, off by default, under
CULLING in Settings > Library.

**Off by default.** On a second pass, 3 on a frame already at 3 means
keep it. A toggle would clear it, and with Move on the frame would be
gone from view before anyone saw.

**The label's rule.** Over several frames the key clears only when all
of them have that rating, and otherwise sets it on all. 0 always
clears. The question is asked when the key lands, with the sidecars in
hand, not at the press: a frame shown from its index row may not have
its true rating yet. So the key is its own change, `RatingToggle`,
which settles to a plain `Rating` against the frames, and everything
after that (the write, the notice, undo) sees only the rating.

**The keys alone.** Rating in the frame menu and the menu bar names a
value and sets it, and the stars on a tile and in the filmstrip bar keep their own rule.
Move on steps after a clear, as it does when a label key clears.

**The settings file.** `rating_key_clears`; absent is off. An older
build reads past it, and drops it the next time it writes the file.
