# §1127. The look table and the profile off the window's thread (2026-12-29)

§1125 left the chosen look's table read on the window's thread at the
first draw after a choice, a rename, a delete, or a fit, and a chosen
`.dcp` with it. A sync, a paste, or a preset before the first profile
listing waited there for the whole profile folder. On a share that hangs
each held the window.

**The draw asks by name and never looks at the disk** (`by_name`). What
is known of a look or a profile is answered from memory at once; its
file is read, or looked at for a change, on a thread, and the picture is
drawn again when that lands. The newest ask is the only one that lands.
At most four threads read for one use, so three hung files still
leave one for the next choice.

**What stands in meanwhile** is the last look or curve of the same frame,
never another frame's, or none. Only the draw stands on it:

- An export and a thumbnail read the files on their own threads, and wait
  there for the real table.
- The Original beside the edit is not shown until its files are in.
- Values made through a profile (the white pickers, a mask's white
  balance) say the picture is still being read, in the words they had.
- A capture waits for what is out.

A file that is missing or will not read is no look, as before.

**Kept tables** (`greycard-edit-io`'s `kept`): 64 MB of looks, about
twenty tables of 64 nodes, and 32 MB of profiles; it was four looks,
whatever their size. The one used longest ago goes first, the newest
never. No lock is held through a look at a file or a read, so a hung one
holds only who asks for that file. A hover fills the same store, so a
click after it draws at once.

**A profile carried before the first listing waits for it**
(`rows::after_profiles`). Which frames it fits, and whether it has a
curve, is the listing's to say. So a sync, a paste, or a preset that
names one waits for the listing, read off the window's thread, as it
waits for a sidecar or a mosaic: in its turn, under "reading 3
frames...", and then one step on each frame. We tried laying the rest at
once and the profile as a second step. That took two undos, and a quit or
another folder in between left the frames without the profile and nothing
said. Now it is all or nothing. A folder left first, or a profile folder
that does not answer in a minute, drops the whole of it, and the status
line and the log say so; a quit is in the log. What names no profile
waits for nothing.

**Measured** on the window's thread, a debug build on NVMe, medians of
three:

| | before | now |
|---|---|---|
| a look chosen, a 7 MB table | 199 ms | 0.07 ms |
| a profile chosen, a 1 MB `.dcp` | 15 ms | 0.06 ms |

The picture with the new look comes as late as before, about 200 ms; the
window is free meanwhile.

**Left on the window's thread.** A look's rename still rewrites the
presets and the open picture's sidecar there. The order that keeps every
edit naming a look that exists is new files, then every edit, then the
old files gone. On a thread the window would be free between: a preset
saved then would carry the old name past the rewrite, one deleted would
come back, and the open picture's own saves could land before an older
copy. That needs saves held or sent through one writer, which is not
cheap. A sync that moves the white balance still reads each target's raw,
and the profile it names, while the window waits.

**Limits.** What is asked behind a sync that waits for a hung profile
folder waits with it, up to that minute. With all four readers hung, a
fifth look waits for one of them. A real hung share is untested: the
tests hold a read so that it does not return.
