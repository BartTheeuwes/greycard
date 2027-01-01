# §1125. The look sheets off the window's thread (2026-12-29)

§1120 held the looks listing and left four steps on the window's thread:
Delete, Rename, and the end of a camera match each walked the look
folder there, after any walk already out, and the match sheet read it
each time it was shown, a box or a letter of a name included. A share
that hung took the window with it. A frame's save also looked at the
look and profile files its edit names.

**The listing says what to show; the disk has the last word, on a
thread.** A sheet opens over the listing held and asks for a walk. What
the walk finds changed, the open sheet takes in: a table added since is
listed, a name taken since is refused, a look gone closes it. The step
that acts asks the folder itself, off the window's thread:

- **Rename** reads the folder, checks the name against it, and makes the
  files under the new name (`Check`) before any edit is touched. A clash
  the listing did not know is refused there in the same words. A link
  never goes over a file; where the folder takes no links, the copy now
  takes its name by creating it, so nothing can slip in between. Stop
  before the files are made leaves everything as it was.
- **The old files** go on a thread too, after the sheet has closed and
  the list shows the new name. Until they are gone the look is under
  both names, as after any stop. An old file goes only while the new one
  holds the same bytes, and a stop takes back only a file that does: the
  window was let go meanwhile, and another may have taken the name.
- **Delete** counts only files that were there. A look someone else took
  away meanwhile is not called deleted.
- **The match** asks the folder about a name typed before it fits, and
  reads the looks there again to plan, as before. A table that comes
  under a look's name during the fit is no longer replaced, with Replace
  on too: the plan did not know of it. The group's line says why.

**A change of ours is in the held listing at once** (`changed_in`), by
its names and with nothing read. A walk that began before the change is
made again before it is held, so it cannot bring a deleted look back.

**What a file is** (a link, or in a folder reached through one) is now
the walk's to say, kept on the entry (`Place`). The panel asked the disk
that each time it showed the look.

**Asked for a look the listing has no file of**, the window says nothing
until a walk begun since is done. If that takes over two seconds the
sheet does not come up by itself: the user is at something else, and
Return would answer it. Before the first listing the match sheet shows
no groups, since it cannot say what a fit would replace.

**A save's key** is made with the look and the profile as last read for
any key (`develop_key_kept`). It was a `stat` of each file, and the whole
file hashed when new or written in the last two seconds. The key is a
hint: the thumbnail's thread, the pool, and the index each read the
files for their own, and nothing in the sidecar comes of it. When a file
named has not been read yet this run, or not since the folder changed,
the tile is marked as behind until its thumbnail has read it. A rating
can then show that mark for a moment, the first time.

**Measured** on the window's thread (a debug build, NVMe, looks over 50
folders, headers already read; medians of 15):

| | 100 looks | 5,000 looks |
|---|---|---|
| a sheet opening, a delete's or a fit's end: the walk, before | 2.0 ms | 38 ms |
| Rename pressed, before | 2.3 ms | 40 ms |
| the match sheet at each show, before | 2.3 ms | 47 ms |
| Delete opens, now | 0.2 ms | 0.2 ms |
| Rename opens, now | 0.2 ms | 1.5 ms |
| a rename or delete put in the list, now | 0.5 ms | 10 ms |

A save's key with a 7 MB table: 1.2 ms when the file is hashed, 0.23 ms
otherwise, 0.17 ms now. On a local disk the save was never slow; the
gain is on a share.

**Left on the window's thread.** The chosen look's table is still read
at the first draw after a choice, a rename, a delete, or a fit, so a
share that hangs then still holds the window. Presets that name a
renamed look are rewritten there, and the open picture's sidecar.

**Limits.** A real hung share is untested; the tests hold a walk so that
it does not return.
