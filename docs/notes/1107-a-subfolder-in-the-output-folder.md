# §1107. A Subfolder in the Output folder (2026-12-28)

The export menu's Subfolder was always made beside each original, and
an Output folder was the other way to export: choosing one emptied the
Subfolder, since the field would otherwise have won. A photographer who
sends every shoot to one place, `~/Exports`, with `web` and `print`
inside it, had to choose the inner folder itself each time, and a
preset could not name it (issue 1013).

One row now decides where the files go. Output folder says "Beside each
original" until a folder is chosen, and Reset, shown beside a chosen
folder, goes back to that. Subfolder is only a name inside it. The first
form of this had a choice under the Subfolder field instead; Alan Chen
proposed the one row, and Jess agreed.

**Beside each original with no subfolder is new.** Before a folder was
chosen, a set went into the folder of the frame on screen, all of it. It
now goes each frame into its own, as the row says.

**What is kept.** The place is a field of the sheet, `export_place`, so a
preset, the last settings, and a queued batch each keep their own. The
folder itself stays the menu's, as before. Reset leaves the folder
remembered, for the chooser to open on.

**From before.** A sheet with no `export_place` goes where it went:
beside each original with a subfolder, whatever folder was remembered,
and to the folder with none. So nobody's files move at the update, and
nor do an older preset's. With no folder ever chosen, the last settings
read as beside each original.

The queue's `Set` always held both a folder and a subfolder, and the
folder won. Now the two together are the subfolder inside the folder, in
the one place the names are given (`queue::named_as`), so the overwrite
question, the numbering, and the queue's batches follow. The Output
folder itself is still never made: only what is inside it is, so a drive
not mounted is not written over by a folder of its name. A subfolder
that turns out to be a frame's own folder counts as beside that frame,
and minds the camera's files there.

In the top bar's Export menu, a preset kept in the Output folder asks for
that folder first, and so do the two quick exports. One kept beside each
original exports at once.
