# §1138. Rename a preset, and ask before a save over one (2026-12-30)

Issue 811: a preset could not be renamed in the window, and a save under
a name in use wrote over the preset that had it without a word.

## The name and the file

A preset's name is a field inside its file, and the file's own name is
made from it (`preset::slug`). `Store::rename` changes both, the field
first, written whole through a temporary file, then the file, by
`rename_noreplace` in the folder it is in. A stop between the two leaves
a whole preset of the new name in a file of the old, which the list, the
star, and the default preset all still find; the other order would leave
a file nothing points at. Only the name field is changed: the rest is
kept as it reads, so what a newer build wrote and this one does not know
stays, though the fields may come out in another order.

A file in the way is never written over. The file takes the first free
of `gold`, `gold-2`, as a move to a group does, since nobody sees that
name. When only the case changes the file stays as it is, so no
file system's idea of case matters. If the system will not rename the
file, it keeps its old name and the log says so.

The name itself may hold anything, a slash included, as a saved
preset's always could. The file name is where the platforms' rules
apply, and `slug` now covers the two it missed: a name Windows keeps for
a device (`con`) gets `-preset` after it, and a long one is cut at 200
bytes. The device list is the look rename's.

A name is one preset's across all the groups: a save, an import, and a
lookup by name go by that. So a name taken in any group is refused, not
only in the preset's own. All of them compare by `same_name`, case aside
for every letter. The save and the import took only ASCII before, so
"ÉTÉ" saved over "Été" was a second preset written into the first one's
file, and imported beside it was a second in the list.

A save also wrote over a preset of *another* name when both came to one
file name ("Warm!" and "Warm?"). With renames, that would have caught a
renamed preset whose file had kept its old name. It takes a free file
now.

## What follows and what does not

- The star and the default preset are kept by the file's path under the
  store, and take the new one.
- The import's **Preset** is kept by name, and takes the new one, after
  a save over the preset in another case too.
- A history step says "Preset: Portra" after the rename too. It is a
  record of what was laid that day, and the step holds the settings
  themselves, so nothing looks the preset up by it.
- A script that names the preset (`greycard presets`, an import from the
  command line) is outside our reach.
- Export presets and filter presets are other lists, and no key is bound
  to a preset.

## The window

**Rename...** sits after **Move to group**. A preset greycard ships has
none, as the menu leaves out what does not apply; shipped means the file
is still as a build wrote it, so one saved over is the user's and can be
renamed.

The sheet is the group sheet, which is the collections' card: a field, a
refusal as the name is typed, Enter for the button. We did not take the
look rename's card. It counts frames, lists files, and can be stopped,
because a look is several files that every sidecar names; a preset is one
file that no sidecar does. What the two share is the thread helper
(`off_thread`) and the device names. The list held answers as the name is
typed, and the store is asked again on the thread, so a name taken
meanwhile is refused too. While the thread is out the sheet stays up and
takes nothing.

The save sheet asks in place, as the export sheet's preset row does: the
button reads **Replace** and a line names the preset that is there. Enter
in the name goes to the button and does not answer it. A preset the list
did not have yet, saved by another window, is found at the press, and the
same question is put then.
