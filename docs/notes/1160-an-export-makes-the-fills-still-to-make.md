# §1160. An export makes the fills still to make (2026-12-30)

Export the open photo while its fills are still being made, with a GPU
and the Detail section on: the file came out without them, the removed
objects still in it, and nothing said so.

**Why.** The window shows its picture before its fills and makes them
one a round after it (§569). An export of the open frame starts from
what the window kept. The patched picture in memory is not started from
while a fill it lacks could be made (`Kept::resume`), but the picture
before the sharpen, kept on the device, is not asked about its fills.
The export started from that one, past the retouch, so no fill was made
or reported left out. It takes a stage on the device before the sharpen,
such as the global Clarity: without one that picture is the one in
memory.

**The rule.** An export lets go of every kept picture that lacks a fill
before its walk (`Kept::drop_unmade`), as the window's fill rounds do. It
works on its own copy of what is kept, so the window loses nothing. With
every fill made nothing is let go, and the export costs what it did.
