# §1120. The looks listing held (2026-12-29)

Opening LOOK walked the look folder on the window's thread, and so did
each open of a frame (§708 and §790 left it so). The step after it
walked the folder a second time, to ask whether the pictures' keys had
moved. A folder of thousands stalled the window, and a share that hung
would have held it.

**The design.** The listing is held as the camera profiles' is (§708):
`greycard_edit_io::looks` keeps the entries, a generation, and each
file's length and time. The window shows the held listing and asks for
a walk on a thread of its own, one at a time, through the profiles'
queue type. A walk is asked at the start, at each open of a frame, and
as LOOK opens. A listing that differs is shown when it comes; one that
does not changes nothing on the panel.

- **Always the whole walk.** The profiles look at their folders' times
  first, and at the files of the one camera shown. Every look is on
  show, so every file would be looked at anyway; with its header kept,
  a file costs a `stat`.
- **The generation moves with a file's length or time too**, not only
  with the list. A table replaced under the same header lists the same,
  and the chosen one must still be read again. So the chosen table is
  asked for again only when something changed, where every opening of
  LOOK asked before.
- **What the keys are made under** (`Edited::files_moved`) is asked off
  the window's thread as well, by its own queue. It held the lock on the
  directories' names through its walk, which the window takes for a key;
  it lets go first now.
- **Before the first walk is done** the chosen look is shown by its name
  alone. Nothing is called missing, and the folder is not said to be
  empty. The start's walk has its own thread, so a profile folder that
  hangs holds back no look.

**Left on the window's thread.** Delete, Rename, and the end of a camera
match act on the files as they are now, and walk the folder there
(`looks_now`), after any walk already out. What the Delete or Rename
sheet finds is put in the list as it opens (`looks_for_sheet`): the next
walk finds it held already, and would show nothing. The camera match's
sheet reads the folder each time it is shown. The chosen look's table is read there too, once a choice.

**Measured** (looks over 50 folders, NVMe, a debug build on a busy
machine, the headers already read): the window's thread as LOOK opens,
4.7 ms before and 0.09 ms after with 100 looks, 68 ms and 0.09 ms with
5,000. A changed list of 5,000 takes 10 ms to put up.

**Limits.** A table replaced inside one tick of the file system's time
at the same length is not seen, as before. A hung share and the
threaded path in a running window are untested.
